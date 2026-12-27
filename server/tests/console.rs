mod support;

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::Method;
use rookery::pve::{GuestId, GuestKind, PveClient, PveError};
use serde_json::{Value, json};
use support::fake_console::{PROMPT, TICKET, VNC_PASSWORD};
use support::fake_pve::{FakePve, SECRET};
use support::{Admin, TestServer, node_input};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

const TERMPROXY: &str = "/nodes/node-a/lxc/102/termproxy";

type Socket = WebSocketStream<reqwest::Upgraded>;

async fn add(server: &TestServer, admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "online")
        .await;
    while server.state.guests.get(id, 102).is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    id
}

async fn ask(
    server: &TestServer,
    id: i64,
    vmid: u32,
    cookie: &str,
    origin: &str,
) -> reqwest::Response {
    let http = reqwest::Client::builder()
        .no_proxy()
        .tls_danger_accept_invalid_certs(true)
        .http1_only()
        .build()
        .unwrap();
    http.get(server.url(&format!("/api/nodes/{id}/guests/{vmid}/console")))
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

async fn open(server: &TestServer, admin: &Admin<'_>, id: i64, vmid: u32) -> Socket {
    let response = ask(server, id, vmid, &admin.cookie, &server.origin()).await;
    assert_eq!(response.status(), 101);
    let upgraded = response.upgrade().await.unwrap();
    WebSocketStream::from_raw_socket(upgraded, Role::Client, None).await
}

/// The next message that is not part of the protocol.
async fn next(socket: &mut Socket) -> Message {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next());
        let message = message.await.expect("no message").expect("closed").unwrap();
        if !matches!(message, Message::Ping(_) | Message::Pong(_)) {
            return message;
        }
    }
}

async fn first(socket: &mut Socket) -> Value {
    let message = next(socket).await;
    assert!(message.is_text(), "{message:?}");
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

async fn refused(response: reqwest::Response, status: u16, code: &str) {
    assert_eq!(response.status(), status);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], code);
}

#[tokio::test]
async fn console_relays_both_ways() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let mut socket = open(&server, &admin, id, 102).await;
    assert_eq!(first(&mut socket).await, json!({ "screen": "terminal" }));
    // The "OK" of the node is not for the browser.
    assert_eq!(next(&mut socket).await.into_data(), PROMPT.as_bytes());
    let typed = Message::binary("0:2:è".as_bytes().to_vec());
    socket.send(typed).await.unwrap();
    assert_eq!(next(&mut socket).await.into_data(), "è".as_bytes());
    // The node ends it, and the browser is told.
    fake.consoles().close_all();
    assert!(next(&mut socket).await.is_close());
}

#[tokio::test]
async fn vm_opens_a_screen_with_its_password() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let mut socket = open(&server, &admin, id, 101).await;
    let expected = json!({ "screen": "vnc", "password": VNC_PASSWORD });
    assert_eq!(first(&mut socket).await, expected);
    assert_eq!(next(&mut socket).await.into_data(), &b"RFB 003.008\n"[..]);
    let requests = fake.requests();
    let asked = requests.iter().find(|r| r.path.ends_with("/vncproxy"));
    assert_eq!(asked.unwrap().body, "websocket=1&generate-password=1");
}

#[tokio::test]
async fn serial_vm_opens_a_terminal() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let config = json!({ "vga": "serial0", "digest": "a" });
    fake.respond("GET", "/nodes/node-a/qemu/101/config", 200, config);
    let id = add(&server, &admin, &fake).await;
    let mut socket = open(&server, &admin, id, 101).await;
    assert_eq!(first(&mut socket).await, json!({ "screen": "terminal" }));
    assert_eq!(next(&mut socket).await.into_data(), PROMPT.as_bytes());
    // Not the display that it will have after a restart.
    let requests = fake.requests();
    let mut configs = requests
        .iter()
        .filter(|request| request.path.ends_with("/101/config"));
    assert!(configs.any(|request| request.query == "current=1"));
}

#[tokio::test]
async fn other_origin_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    for origin in ["https://other.example", "null", ""] {
        let response = ask(&server, id, 102, &admin.cookie, origin).await;
        refused(response, 403, "wrong_origin").await;
    }
    let asked = fake.requests();
    assert!(!asked.iter().any(|request| request.method == "POST"));
}

#[tokio::test]
async fn no_session_no_console() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let response = ask(&server, id, 102, "", &server.origin()).await;
    refused(response, 401, "login_required").await;
}

#[tokio::test]
async fn page_can_ask_before_it_connects() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let path = |vmid| format!("/api/nodes/{id}/guests/{vmid}/console");
    assert_eq!(admin.get(&path(102)).await.0, 204);
    assert_eq!(admin.get(&path(999)).await.0, 404);
    let list = json!([{ "vmid": 102, "name": "guest-102", "status": "stopped" }]);
    fake.respond("GET", "/nodes/node-a/lxc", 200, list);
    while server.state.guests.get(id, 102).unwrap().status.running {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (status, body) = admin.get(&path(102)).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("not_running"))
    );
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    let (status, body) = admin.get(&path(102)).await;
    assert_eq!((status, &body["error"]["code"]), (409, &json!("node_off")));
}

#[tokio::test]
async fn token_without_the_privilege_is_told() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let permissions = json!({ "/": { "Sys.Audit": 1, "VM.Audit": 1 } });
    fake.respond("GET", "/access/permissions", 200, permissions);
    let id = add(&server, &admin, &fake).await;
    // The privileges are read after the first answer of the node.
    let known = |entry: &Value| entry["missing_privileges"] != json!([]);
    admin.wait_for(id, known).await;
    let response = ask(&server, id, 102, &admin.cookie, &server.origin()).await;
    refused(response, 403, "missing_privilege").await;
}

#[tokio::test]
async fn refusal_of_the_node_is_told() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    fake.respond("POST", TERMPROXY, 500, json!("no such container"));
    let id = add(&server, &admin, &fake).await;
    let mut socket = open(&server, &admin, id, 102).await;
    let error = first(&mut socket).await;
    assert_eq!(error["error"]["code"], "proxmox_error");
    assert!(next(&mut socket).await.is_close());
}

#[tokio::test]
async fn logout_closes_the_console() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let mut socket = open(&server, &admin, id, 102).await;
    first(&mut socket).await;
    next(&mut socket).await;
    fake.consoles().wait_for_open(1).await;
    let (status, _) = admin.send(Method::POST, "/api/logout", Value::Null).await;
    assert_eq!(status, 204);
    let Message::Close(Some(frame)) = next(&mut socket).await else {
        panic!("not a close");
    };
    assert_eq!(frame.reason.as_str(), "login_required");
    fake.consoles().wait_for_open(0).await;
}

#[tokio::test]
async fn changed_certificate_gets_nothing() {
    let guest = GuestId {
        vmid: 102,
        kind: GuestKind::Container,
    };
    let fake = FakePve::start().await;
    let other = FakePve::start().await.fingerprint();
    let client = PveClient::new(fake.endpoint(), &other, FakePve::token()).unwrap();
    let result = client.open_console("node-a", guest).await;
    assert!(matches!(result, Err(PveError::FingerprintMismatch { .. })));
    assert!(fake.requests().is_empty());

    // The same when it changes between the ticket and its use.
    let ticket = json!({ "user": "u", "ticket": TICKET, "port": 5900, "upid": "x" });
    fake.respond_after(Duration::from_millis(300), "POST", TERMPROXY, 200, ticket);
    let client = PveClient::new(fake.endpoint(), &fake.fingerprint(), FakePve::token()).unwrap();
    let swap = async {
        while fake.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        fake.swap_certificate().await;
    };
    let (result, ()) = tokio::join!(client.open_console("node-a", guest), swap);
    assert!(matches!(result, Err(PveError::FingerprintMismatch { .. })));
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test]
async fn ticket_never_reaches_the_browser() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    for vmid in [101, 102] {
        let mut socket = open(&server, &admin, id, vmid).await;
        let mut seen = Vec::new();
        for _ in 0..2 {
            seen.extend_from_slice(&next(&mut socket).await.into_data());
        }
        let seen = String::from_utf8_lossy(&seen).into_owned();
        assert!(!seen.contains("PVEVNC") && !seen.contains(TICKET), "{seen}");
        assert!(!seen.contains(SECRET), "{seen}");
    }
    // An error of the node that repeats it is not passed on either.
    fake.respond("POST", TERMPROXY, 200, json!({ "ticket": TICKET }));
    let mut socket = open(&server, &admin, id, 102).await;
    let error = first(&mut socket).await.to_string();
    assert!(error.contains("invalid_answer") && !error.contains("PVEVNC"));
}

#[tokio::test]
async fn large_paste_is_split() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let mut socket = open(&server, &admin, id, 102).await;
    first(&mut socket).await;
    next(&mut socket).await;
    let paste: Vec<u8> = (0..300_000_u32).map(|n| b'a' + (n % 23) as u8).collect();
    socket.send(Message::binary(paste.clone())).await.unwrap();
    let mut back = Vec::new();
    while back.len() < paste.len() {
        back.extend_from_slice(&next(&mut socket).await.into_data());
    }
    assert!(back == paste);
    let frames = fake.consoles().frames();
    assert!(frames.len() >= 3);
    assert!(frames.iter().all(|frame| frame.len() <= 128 * 1024));
}

#[tokio::test]
async fn ninth_console_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let mut open_ones = Vec::new();
    for _ in 0..8 {
        let mut socket = open(&server, &admin, id, 102).await;
        first(&mut socket).await;
        // As a browser does, it answers the pings.
        open_ones.push(tokio::spawn(async move {
            while socket.next().await.is_some() {}
        }));
    }
    let response = ask(&server, id, 102, &admin.cookie, &server.origin()).await;
    refused(response, 409, "too_many_consoles").await;
    // A closed one leaves its place.
    open_ones.pop().unwrap().abort();
    fake.consoles().wait_for_open(7).await;
    let path = format!("/api/nodes/{id}/guests/102/console");
    for _ in 0..200 {
        if admin.get(&path).await.0 == 204 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the place is still taken");
}

#[tokio::test]
async fn closed_page_closes_the_node_side() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let mut socket = open(&server, &admin, id, 102).await;
    first(&mut socket).await;
    fake.consoles().wait_for_open(1).await;
    drop(socket);
    fake.consoles().wait_for_open(0).await;
}

#[tokio::test]
async fn silent_browser_is_closed() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    // It is open, but it is never read: no answer to the pings.
    let mut socket = open(&server, &admin, id, 102).await;
    first(&mut socket).await;
    fake.consoles().wait_for_open(1).await;
    fake.consoles().wait_for_open(0).await;
}
