mod support;

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::Method;
use rookery::upgrade::Upgrades;
use serde_json::{Value, json};
use support::client::Client;
use support::fake_console::Tmux;
use support::fake_pve::FakePve;
use support::{Admin, Events, TestServer, node_input};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

const ROOT: &str = "root password of the node";
const NOW: i64 = 1_800_000_000;
const PENDING: &str = "/nodes/node-a/apt/update";

type Socket = WebSocketStream<reqwest::Upgraded>;

/// A node that checked for updates `age` seconds ago.
async fn add(admin: &Admin<'_>, fake: &FakePve, age: i64) -> i64 {
    let task = json!([{ "upid": "x", "type": "aptupdate", "id": "", "user": "root@pam",
        "starttime": NOW - age, "endtime": NOW - age, "status": "OK" }]);
    fake.respond("GET", "/nodes/node-a/tasks", 200, task);
    fake.set_root(ROOT, None);
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    for _ in 0..500 {
        if admin.get("/api/updates").await.1[0].is_object() {
            return id;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no updates");
}

/// The status, and the code of the error or whether the node keeps the installation.
async fn upgrade(admin: &Admin<'_>, id: i64) -> (u16, Value) {
    send(admin, id, json!({ "proof": { "password": ROOT } })).await
}

async fn reopen(admin: &Admin<'_>, id: i64) -> (u16, Value) {
    let body = json!({ "proof": { "password": ROOT }, "reopen": true });
    send(admin, id, body).await
}

async fn send(admin: &Admin<'_>, id: i64, body: Value) -> (u16, Value) {
    let path = format!("/api/nodes/{id}/upgrade");
    let (status, body) = admin.send(Method::POST, &path, body).await;
    let error = body["error"]["code"].clone();
    let said = if status < 300 {
        body["kept"].clone()
    } else {
        error
    };
    (status, said)
}

async fn ask(server: &TestServer, id: i64, cookie: &str, origin: &str) -> reqwest::Response {
    let http = reqwest::Client::builder()
        .no_proxy()
        .tls_danger_accept_invalid_certs(true)
        .http1_only()
        .build()
        .unwrap();
    http.get(server.url(&format!("/api/nodes/{id}/upgrade/terminal")))
        .header("cookie", cookie)
        .header("origin", origin)
        .header("connection", "upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "AAAAAAAAAAAAAAAAAAAAAA==")
        .send()
        .await
        .unwrap()
}

struct Page {
    socket: Socket,
    shown: String,
}

impl Page {
    async fn open(server: &TestServer, admin: &Admin<'_>, id: i64) -> Page {
        let response = ask(server, id, &admin.cookie, &server.origin()).await;
        assert_eq!(response.status(), 101);
        let upgraded = response.upgrade().await.unwrap();
        let socket = WebSocketStream::from_raw_socket(upgraded, Role::Client, None).await;
        let mut page = Page {
            socket,
            shown: String::new(),
        };
        assert_eq!(page.said().await.unwrap()["screen"], "terminal");
        page
    }

    /// The next thing that Rookery says, after the output. Nothing when it closes.
    async fn said(&mut self) -> Option<Value> {
        // A ping is not an answer, so the limit is for all of it.
        let limit = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let next = tokio::time::timeout_at(limit, self.socket.next());
            match next.await.expect("silence")?.ok()? {
                Message::Text(text) => return Some(serde_json::from_str(&text).unwrap()),
                Message::Binary(data) => self.shown += std::str::from_utf8(&data).unwrap(),
                Message::Close(_) => return None,
                _ => {}
            }
        }
    }

    async fn shows(&mut self, wanted: &str) {
        while !self.shown.contains(wanted) {
            let next = tokio::time::timeout(Duration::from_secs(5), self.socket.next());
            let next = next.await;
            let next = next.unwrap_or_else(|_| panic!("no {wanted:?} in {:?}", self.shown));
            if let Message::Binary(data) = next.unwrap().unwrap() {
                self.shown += std::str::from_utf8(&data).unwrap();
            }
        }
    }

    async fn types(&mut self, text: &str) {
        self.socket
            .send(Message::binary(text.to_owned()))
            .await
            .unwrap();
    }
}

async fn event(events: &mut Events, wanted: impl Fn(&Value) -> bool) -> Value {
    loop {
        let next = events.next_of("updates");
        let next = tokio::time::timeout(Duration::from_secs(5), next).await;
        let list = next.expect("no such event").unwrap();
        if wanted(&list[0]) {
            return list[0].clone();
        }
    }
}

fn typed(fake: &FakePve) -> Vec<String> {
    let frames = fake.consoles().frames();
    frames
        .into_iter()
        .map(|frame| String::from_utf8(frame).unwrap())
        .collect()
}

async fn wait_for_typed(fake: &FakePve, wanted: &str) {
    for _ in 0..500 {
        if typed(fake).iter().any(|text| text == wanted) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no {wanted:?} in {:?}", typed(fake));
}

#[tokio::test]
async fn page_can_leave_and_return() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    assert_eq!(upgrade(&admin, id).await, (201, json!(false)));
    let mut page = Page::open(&server, &admin, id).await;
    page.shows("Starting system upgrade").await;
    page.types("0:2:y\r").await;
    wait_for_typed(&fake, "0:2:y\r").await;
    drop(page);
    fake.consoles().write(b"Setting up bash ...\r\n");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut page = Page::open(&server, &admin, id).await;
    page.shows("Setting up bash").await;
    assert!(page.shown.starts_with("Starting system upgrade"));
    let opened = fake.requests();
    let opened = opened
        .iter()
        .filter(|one| one.path.ends_with("/vncwebsocket"));
    // The shell that looked for tmux, and the installation.
    assert_eq!(opened.count(), 2);
    // Without pages too, Proxmox hears from the terminal.
    assert!(typed(&fake).iter().filter(|text| *text == "2").count() > 2);
}

#[tokio::test]
async fn ends_before_the_shell() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    upgrade(&admin, id).await;
    let mut events = admin.events().await;
    event(&mut events, |node| {
        node["upgrade"]["outcome"].is_null() && node["upgrade"].is_object()
    })
    .await;
    let mut page = Page::open(&server, &admin, id).await;
    fake.respond("GET", PENDING, 200, json!([]));
    fake.consoles()
        .write(b"\r\nYour System is up-to-date\r\n\r\nstarting ");
    page.shows("starting ").await;
    fake.consoles().write(b"shell\r\nroot@node-a:~# ");
    let said = page.said().await.unwrap();
    assert_eq!(said, json!({ "outcome": { "result": "up_to_date" } }));
    fake.consoles().wait_for_open(0).await;
    let done = event(&mut events, |node| node["upgrade"]["outcome"].is_object()).await;
    assert_eq!(done["upgrade"]["outcome"]["result"], "up_to_date");
    assert_eq!(done["count"], 0);
    // Who comes later still sees it.
    let mut late = Page::open(&server, &admin, id).await;
    assert_eq!(
        late.said().await.unwrap()["outcome"]["result"],
        "up_to_date"
    );
    assert!(late.shown.contains("up-to-date"));
}

#[tokio::test]
async fn lost_connection_is_unknown() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    upgrade(&admin, id).await;
    let mut page = Page::open(&server, &admin, id).await;
    page.shows("Starting").await;
    fake.consoles().close_all();
    assert_eq!(page.said().await.unwrap()["outcome"]["result"], "unknown");
    assert!(page.said().await.is_none());
}

#[tokio::test]
async fn last_size_wins() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    upgrade(&admin, id).await;
    let mut wide = Page::open(&server, &admin, id).await;
    let mut narrow = Page::open(&server, &admin, id).await;
    wide.types("1:200:50:").await;
    wait_for_typed(&fake, "1:200:50:").await;
    narrow.types("1:40:30:").await;
    wait_for_typed(&fake, "1:40:30:").await;
    fake.consoles().write(b"for both");
    wide.shows("for both").await;
    narrow.shows("for both").await;
}

/// Without `tmux`, the end of the terminal would stop the installation half way.
#[tokio::test]
async fn only_a_kept_terminal_ends_after_half_a_day() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    upgrade(&admin, id).await;
    server.clock.advance(13 * 3600);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(server.state.upgrades.is_running(id));
    fake.consoles().close_all();
    let mut events = admin.events().await;
    event(&mut events, |node| node["upgrade"]["outcome"].is_object()).await;

    fake.consoles().set_tmux(Tmux::Empty);
    server.clock.advance(-13 * 3600);
    assert_eq!(upgrade(&admin, id).await, (201, json!(true)));
    let page = Page::open(&server, &admin, id).await;
    // Someone looks at it.
    server.clock.advance(13 * 3600);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(server.state.upgrades.is_running(id));
    drop(page);
    tokio::time::sleep(Duration::from_millis(600)).await;
    server.clock.advance(13 * 3600);
    event(&mut events, |node| {
        node["upgrade"]["outcome"]["result"] == "interrupted"
    })
    .await;
}

/// To look at an installation again must never start one.
#[tokio::test]
async fn reopening_never_starts() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    assert_eq!(reopen(&admin, id).await, (404, json!("upgrade_gone")));
    upgrade(&admin, id).await;
    let mut page = Page::open(&server, &admin, id).await;
    fake.consoles()
        .write(b"\r\nYour System is up-to-date\r\n\r\nstarting shell\r\n");
    let ended = json!({ "outcome": { "result": "up_to_date" } });
    assert_eq!(page.said().await.unwrap(), ended);

    // Another login sees how it ended.
    let login = json!({ "password": support::PASSWORD });
    let other = support::cookie(&server.post("/api/login", login).await);
    let other = server.with_cookie(other).await;
    assert_eq!(
        ask(&server, id, &other.cookie, &server.origin())
            .await
            .status(),
        403
    );
    assert_eq!(reopen(&other, id).await, (200, json!(false)));
    let mut page = Page::open(&server, &other, id).await;
    assert_eq!(page.said().await.unwrap(), ended);
    let asked = fake.requests();
    assert_eq!(
        asked.iter().filter(|one| one.body == "cmd=upgrade").count(),
        1
    );
}

#[tokio::test]
async fn after_a_restart_the_terminal_says_that_the_node_goes_on() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let cookie = admin.cookie.clone();
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Empty);
    upgrade(&admin, id).await;
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    let answer = ask(&server, id, &admin.cookie, &server.origin()).await;
    let body: Value = serde_json::from_str(&answer.text().await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "upgrade_lost");
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "online")
        .await;
    assert_eq!(reopen(&admin, id).await, (201, json!(true)));
}

#[tokio::test]
async fn tmux_keeps_the_installation() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let cookie = admin.cookie.clone();
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Empty);
    assert_eq!(upgrade(&admin, id).await, (201, json!(true)));
    let mut page = Page::open(&server, &admin, id).await;
    fake.consoles().write(b"in tmux");
    page.shows("in tmux").await;
    // Neither the shell nor the line are for the user.
    assert_eq!(page.shown, "in tmux");
    page.types("0:1:y").await;
    wait_for_typed(&fake, "0:1:y").await;
    // Nothing but the size, a question and the line was typed before.
    let all: Vec<_> = typed(&fake)
        .into_iter()
        .filter(|text| text != "2")
        .collect();
    assert_eq!(all.len(), 4, "{all:?}");
    assert!(all[0] == "1:80:24:" && all[1].contains(" echo "));
    assert!(all[2].contains(" exec /bin/sh -c '"));
    // One terminal for the program: the first one of Proxmox was never asked.
    let asked = fake.requests();
    let asks: Vec<_> = asked
        .iter()
        .filter(|one| one.path == "/nodes/node-a/termproxy")
        .collect();
    assert_eq!(asks.len(), 1);

    // Rookery stops, and the node goes on. The check can be old by now.
    let server = server.restart().await;
    fake.consoles().close_all();
    fake.consoles().wait_for_open(0).await;
    server.clock.advance(5 * 24 * 3600);
    let admin = server.with_cookie(cookie).await;
    let mut events = admin.events().await;
    let lost = event(&mut events, |node| node["upgrade"].is_object()).await;
    assert_eq!(lost["upgrade"]["outcome"]["result"], "interrupted");
    let id = lost["node_id"].as_i64().unwrap();
    assert_eq!(
        ask(&server, id, &admin.cookie, &server.origin())
            .await
            .status(),
        404
    );
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "online")
        .await;
    assert_eq!(upgrade(&admin, id).await, (201, json!(true)));
    let mut page = Page::open(&server, &admin, id).await;
    fake.respond("GET", PENDING, 200, json!([]));
    fake.consoles().leave_tmux("end");
    assert_eq!(
        page.said().await.unwrap()["outcome"]["result"],
        "up_to_date"
    );
    assert!(page.shown.ends_with("[exited]\r\n"), "{:?}", page.shown);
    let server = server.restart().await;
    let state = server.state.upgrade_of(id);
    assert_eq!(state, None);
}

#[tokio::test]
async fn end_comes_from_the_node() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Empty);
    // The user answered no, so the three packages are still there.
    upgrade(&admin, id).await;
    let mut page = Page::open(&server, &admin, id).await;
    fake.consoles().leave_tmux("end");
    let remaining = json!({ "outcome": { "result": "remaining", "count": 3 } });
    assert_eq!(page.said().await.unwrap(), remaining);
    // An old node does not say.
    upgrade(&admin, id).await;
    let mut page = Page::open(&server, &admin, id).await;
    fake.respond("GET", PENDING, 403, json!("Permission check failed"));
    fake.consoles().leave_tmux("end");
    assert_eq!(page.said().await.unwrap()["outcome"]["result"], "finished");
    // Another client took it away, but it runs.
    upgrade(&admin, id).await;
    let mut page = Page::open(&server, &admin, id).await;
    fake.consoles().leave_tmux("left");
    assert_eq!(
        page.said().await.unwrap()["outcome"]["result"],
        "interrupted"
    );
}

#[tokio::test]
async fn return_starts_nothing() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Empty);
    upgrade(&admin, id).await;
    fake.consoles().close_all();
    let mut events = admin.events().await;
    event(&mut events, |node| {
        node["upgrade"]["outcome"]["result"] == "interrupted"
    })
    .await;
    // It ended while nobody was there.
    fake.consoles().set_tmux(Tmux::Empty);
    assert_eq!(upgrade(&admin, id).await, (404, json!("upgrade_gone")));
    let state = server.state.upgrade_of(id).unwrap();
    assert_eq!(state.outcome, Some(rookery::upgrade::Outcome::Unknown));
    let asked = fake.requests();
    assert!(!asked.iter().any(|one| one.body == "cmd=upgrade"));
    assert_eq!(upgrade(&admin, id).await, (201, json!(true)));
}

#[tokio::test]
async fn slow_shell_is_waited_for() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Empty);
    fake.consoles().set_deaf(Duration::from_millis(1500));
    assert_eq!(upgrade(&admin, id).await, (201, json!(true)));
    // The line that starts the program is never typed twice.
    let all = typed(&fake);
    assert_eq!(all.iter().filter(|text| text.contains(" exec ")).count(), 1);
}

#[tokio::test]
async fn silent_shell_is_an_error() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Broken);
    let path = format!("/api/nodes/{id}/upgrade");
    let body = json!({ "proof": { "password": ROOT } });
    let (status, body) = admin.send(Method::POST, &path, body).await;
    let error = &body["error"];
    assert_eq!(
        (status, &error["code"]),
        (502, &json!("upgrade_not_started"))
    );
    let said = error["message"].as_str().unwrap();
    assert!(
        said.starts_with("root@node-a") && said.ends_with("Choose 1 or 2"),
        "{said}"
    );
    fake.consoles().wait_for_open(0).await;
    assert!(!typed(&fake).iter().any(|text| text.contains(" exec ")));
    assert_eq!(server.state.upgrade_of(id), None);
    let asked = fake.requests();
    assert!(!asked.iter().any(|one| one.body == "cmd=upgrade"));
}

#[tokio::test]
async fn upgrade_starts_once() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    let (a, b) = tokio::join!(upgrade(&admin, id), upgrade(&admin, id));
    let mut answers = [a, b];
    answers.sort_by_key(|(status, _)| *status);
    assert_eq!(answers[0], (201, json!(false)));
    assert_eq!(answers[1], (409, json!("updates_busy")));
    let asked = fake.requests();
    assert_eq!(
        asked.iter().filter(|one| one.body == "cmd=upgrade").count(),
        1
    );
    // The token of the node is not in it, and the ticket is in nothing that is kept.
    let opened = asked.iter().find(|one| one.body == "cmd=upgrade").unwrap();
    assert!(opened.authorization.is_empty() && !opened.cookie.is_empty());
    for file in std::fs::read_dir(server.dir.path()).unwrap() {
        let data = std::fs::read(file.unwrap().path()).unwrap();
        for secret in [ROOT, "PVE:root@pam", support::fake_console::TICKET] {
            assert!(
                !data
                    .windows(secret.len())
                    .any(|part| part == secret.as_bytes())
            );
        }
    }
    // A check waits for its end.
    let path = format!("/api/nodes/{id}/updates/check");
    let body = json!({ "proof": { "password": ROOT } });
    assert_eq!(admin.send(Method::POST, &path, body).await.0, 409);
}

#[tokio::test]
async fn other_login_gives_the_password_again() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    upgrade(&admin, id).await;
    let login = json!({ "password": support::PASSWORD });
    let other = support::cookie(&server.post("/api/login", login).await);
    let other = server.with_cookie(other).await;
    let refused = ask(&server, id, &other.cookie, &server.origin()).await;
    assert_eq!(refused.status(), 403);
    let foreign = ask(&server, id, &admin.cookie, "https://other.example").await;
    assert_eq!(foreign.status(), 403);
    let nobody = ask(&server, id, "", &server.origin()).await;
    assert_eq!(nobody.status(), 401);
    assert_eq!(upgrade(&other, id).await, (200, json!(false)));
    let mut page = Page::open(&server, &other, id).await;
    page.shows("Starting").await;
}

#[tokio::test]
async fn old_lists_are_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 2 * 24 * 3600 + 1).await;
    assert_eq!(upgrade(&admin, id).await, (409, json!("updates_old")));
    let asked = fake.requests();
    assert!(!asked.iter().any(|one| one.path == "/access/ticket"));
}

#[tokio::test]
async fn updating_node_is_not_shut_down() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Empty);
    upgrade(&admin, id).await;
    let refused = json!("node_updating");
    let stop = async |action: &str| {
        let path = format!("/api/nodes/{id}/{action}");
        let (status, body) = admin.send(Method::POST, &path, json!({})).await;
        (status, body["error"]["code"].clone())
    };
    assert_eq!(stop("shutdown").await, (409, refused.clone()));
    assert_eq!(stop("reboot").await, (409, refused.clone()));
    let client = Client::full(&server, &admin).await;
    let shutdown = [("command", "shutdown")];
    let node = server.state.poller.snapshot()[0]
        .node
        .name_in_api()
        .to_owned();
    let pve = client
        .post(&format!("/nodes/{node}/status"), &shutdown)
        .await;
    assert_eq!(pve.error(), (500, "the node is installing updates"));
    let path = format!("/pve/remotes/{node}/nodes/node-a/status");
    let pdm = client.pdm().post(&path, &shutdown).await;
    assert_eq!(pdm.plain(), (400, "the node is installing updates"));
    let (status, body) = admin
        .send(Method::DELETE, &format!("/api/nodes/{id}"), json!({}))
        .await;
    assert_eq!((status, &body["error"]["code"]), (409, &refused));
    // The connection is lost, but the node goes on.
    fake.consoles().close_all();
    let mut events = admin.events().await;
    event(&mut events, |node| {
        node["upgrade"]["outcome"]["result"] == "interrupted"
    })
    .await;
    assert_eq!(stop("shutdown").await, (409, refused));
    let sent = fake.requests();
    assert!(
        !sent
            .iter()
            .any(|one| one.method == "POST" && one.path == "/nodes/node-a/status")
    );
    fake.consoles().set_tmux(Tmux::Empty);
    upgrade(&admin, id).await;
    assert_eq!(stop("shutdown").await.0, 202);
}

#[tokio::test]
async fn reboot_ends_what_tmux_kept() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Empty);
    upgrade(&admin, id).await;
    fake.consoles().close_all();
    let mut events = admin.events().await;
    event(&mut events, |node| {
        node["upgrade"]["outcome"]["result"] == "interrupted"
    })
    .await;
    assert!(server.state.is_upgrading(id));
    server.clock.advance(3600);
    let text = include_str!("fixtures/pve/node-status.json");
    let mut status: Value = serde_json::from_str(text).unwrap();
    status["uptime"] = json!(60);
    fake.respond("GET", "/nodes/node-a/status", 200, status);
    for _ in 0..500 {
        if !server.state.is_upgrading(id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!server.state.is_upgrading(id));
    let saved = async || {
        let upgrades = Upgrades::load(&server.state.nodes).await.unwrap();
        upgrades.state(&server.state.nodes, id, None).is_some()
    };
    for _ in 0..500 {
        if !saved().await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The node is off when Rookery starts again, and nothing is left to find.
    fake.stop();
    let server = server.restart().await;
    assert!(!server.state.is_upgrading(id));
}

/// The password is accepted and the shell of root does not answer yet.
#[tokio::test]
async fn node_that_opens_an_installation_is_not_shut_down() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    fake.consoles().set_tmux(Tmux::Broken);
    let others = async {
        fake.consoles().wait_for_open(1).await;
        let mut codes = Vec::new();
        for (method, path) in [
            (Method::POST, format!("/api/nodes/{id}/shutdown")),
            (Method::POST, format!("/api/nodes/{id}/reboot")),
            (Method::DELETE, format!("/api/nodes/{id}")),
        ] {
            let (status, body) = admin.send(method, &path, json!({})).await;
            codes.push((status, body["error"]["code"].clone()));
        }
        codes
    };
    let (_, codes) = tokio::join!(upgrade(&admin, id), others);
    assert_eq!(codes, vec![(409, json!("node_updating")); 3]);
    let path = format!("/api/nodes/{id}");
    assert_eq!(admin.send(Method::DELETE, &path, json!({})).await.0, 204);
}

/// Without `tmux` the work is lost with Rookery, so the terminal says what to do.
#[tokio::test]
async fn after_a_restart_the_terminal_says_what_to_do() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let cookie = admin.cookie.clone();
    let id = add(&admin, &fake, 60).await;
    upgrade(&admin, id).await;
    let server = server.restart().await;
    let answer = ask(&server, id, &cookie, &server.origin()).await;
    let body: Value = serde_json::from_str(&answer.text().await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "upgrade_unknown");
}

#[tokio::test]
async fn logout_leaves_the_installation() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    upgrade(&admin, id).await;
    let mut page = Page::open(&server, &admin, id).await;
    page.shows("Starting system upgrade").await;
    let (status, _) = admin.send(Method::POST, "/api/logout", Value::Null).await;
    assert_eq!(status, 204);
    assert!(page.said().await.is_none());
    // Long enough for the next looks at the terminal.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(server.state.upgrades.is_running(id));
    fake.consoles().wait_for_open(1).await;
}

#[tokio::test]
async fn too_long_a_message_never_reaches_the_node() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    upgrade(&admin, id).await;
    let mut page = Page::open(&server, &admin, id).await;
    page.types(&"x".repeat(1024 * 1024)).await;
    assert!(page.said().await.is_none());
    assert!(server.state.upgrades.is_running(id));
    assert!(
        fake.consoles()
            .frames()
            .iter()
            .all(|one| one.len() < 1024 * 1024)
    );
}

/// When the service stops, it waits for the work that would stop with it.
#[tokio::test]
async fn rookery_waits_before_it_stops() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, 60).await;
    let wait = async |limit: u64| {
        let started = std::time::Instant::now();
        let limit = Duration::from_millis(limit);
        server.state.upgrades.wait(limit).await;
        started.elapsed()
    };
    assert!(wait(5000).await < Duration::from_millis(500));
    upgrade(&admin, id).await;
    assert!(wait(600).await >= Duration::from_millis(600));
    let end = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        fake.consoles().close_all();
    };
    let (waited, ()) = tokio::join!(wait(10_000), end);
    assert!(waited >= Duration::from_millis(300) && waited < Duration::from_secs(5));
    // The node goes on without Rookery.
    fake.consoles().set_tmux(Tmux::Empty);
    assert_eq!(upgrade(&admin, id).await, (201, json!(true)));
    assert!(wait(5000).await < Duration::from_millis(500));
}
