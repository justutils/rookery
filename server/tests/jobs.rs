mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, WAKE_PORT, node_input};
use tokio::net::UdpSocket;

const LXC: &str = "/nodes/node-a/lxc";
const UPID: &str = "UPID:node-a:0000000A:00000001:6B49D200:vzstart:102:user@pve!panel:";

async fn add(server: &TestServer, admin: &Admin<'_>, fake: &FakePve, mac: Option<&str>) -> i64 {
    let mut input = node_input(fake);
    input["broadcast"] = json!("127.0.0.1");
    input["mac"] = json!(mac);
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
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

async fn off(admin: &Admin<'_>, fake: &FakePve, id: i64) {
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
}

/// Makes container 102 running or not, and every action give the same task.
fn guest(fake: &FakePve, status: &str) {
    let list = json!([{ "vmid": 102, "name": "guest-102", "status": status, "uptime": 5 }]);
    fake.respond("GET", LXC, 200, list);
    for action in ["start", "shutdown", "stop", "reboot"] {
        let path = format!("{LXC}/102/status/{action}");
        fake.respond("POST", &path, 200, json!(UPID));
    }
}

fn task(fake: &FakePve, answer: Value) {
    let path = format!("/nodes/node-a/tasks/{UPID}/status");
    fake.respond("GET", &path, 200, answer);
}

fn running() -> Value {
    json!({ "status": "running" })
}

fn ended(text: &str) -> Value {
    json!({ "status": "stopped", "exitstatus": text })
}

async fn act(admin: &Admin<'_>, id: i64, action: &str, body: Value) -> (u16, Value) {
    let path = format!("/api/nodes/{id}/guests/102/{action}");
    admin.send(Method::POST, &path, body).await
}

async fn act_well(admin: &Admin<'_>, id: i64, action: &str) -> i64 {
    let (status, job) = act(admin, id, action, json!({ "turn_on_node": true })).await;
    assert_eq!(status, 202, "{job}");
    job["id"].as_i64().unwrap()
}

fn job(server: &TestServer, id: i64) -> Value {
    let jobs = server.state.jobs.snapshot();
    json!(jobs.iter().find(|job| job.id == id))
}

async fn wait(server: &TestServer, id: i64, wanted: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..500 {
        last = job(server, id);
        if wanted(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("still {last}");
}

fn step(step: &'static str) -> impl Fn(&Value) -> bool {
    move |job| job["step"] == step
}

fn sent(fake: &FakePve) -> Vec<String> {
    let requests = fake.requests().into_iter();
    let sent = requests.filter(|request| request.method == "POST");
    sent.map(|request| request.path.rsplit('/').next().unwrap().to_owned())
        .collect()
}

async fn listen_for_wake() -> UdpSocket {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    WAKE_PORT.set(socket.local_addr().unwrap().port());
    socket
}

async fn woken(socket: &UdpSocket) -> bool {
    let mut buffer = [0; 200];
    let wait = Duration::from_millis(200);
    let received = tokio::time::timeout(wait, socket.recv(&mut buffer)).await;
    received.is_ok()
}

async fn when_off(admin: &Admin<'_>, choice: &str) {
    let body = json!({ "node_off": choice });
    let (status, saved) = admin.send(Method::PUT, "/api/settings", body.clone()).await;
    assert_eq!((status, saved), (200, body));
}

#[tokio::test]
async fn action_is_followed_to_the_end() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    task(&fake, running());
    let id = add(&server, &admin, &fake, None).await;
    let mut events = admin.events().await;
    let started = act_well(&admin, id, "start").await;
    let found = wait(&server, started, step("running")).await;
    assert_eq!(found["upid"], UPID);
    assert_eq!(found["guest_name"], "guest-102");
    assert_eq!(found["outcome"], Value::Null);
    guest(&fake, "running");
    task(&fake, ended("OK"));
    let found = wait(&server, started, step("done")).await;
    assert_eq!(found["outcome"], "ok");
    // The list is read before the job ends, so the page never shows the old state.
    assert_eq!(
        json!(server.state.guests.get(id, 102).ok().unwrap())["state"],
        "running"
    );
    assert_eq!(sent(&fake), ["start"]);
    loop {
        let jobs = events.next_of("jobs").await.unwrap();
        if jobs[0]["outcome"] == "ok" {
            break;
        }
    }
}

#[tokio::test]
async fn failed_task_shows_the_proxmox_message() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    task(&fake, ended("no space left"));
    let log = json!([{ "n": 1, "t": "first" }, { "n": 2, "t": "second" }]);
    fake.respond("GET", &format!("/nodes/node-a/tasks/{UPID}/log"), 200, log);
    let id = add(&server, &admin, &fake, None).await;
    let started = act_well(&admin, id, "start").await;
    let found = wait(&server, started, step("done")).await;
    assert_eq!(found["outcome"], "failed");
    assert_eq!(found["message"], "no space left");
    let (status, text) = admin
        .get(&format!("/api/nodes/{id}/task-log?upid={UPID}"))
        .await;
    assert_eq!((status, &text["lines"]), (200, &json!(["first", "second"])));
    // Once read, it can be put away.
    let path = format!("/api/jobs/{started}");
    assert_eq!(admin.send(Method::DELETE, &path, Value::Null).await.0, 204);
    assert_eq!(job(&server, started), Value::Null);
}

#[tokio::test]
async fn refused_action_fails_with_the_reason() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    let path = format!("{LXC}/102/status/start");
    fake.respond("POST", &path, 403, json!("Permission check failed"));
    let id = add(&server, &admin, &fake, None).await;
    let started = act_well(&admin, id, "start").await;
    let found = wait(&server, started, step("done")).await;
    assert_eq!(found["outcome"], "failed");
    assert!(
        found["message"]
            .as_str()
            .unwrap()
            .contains("Permission check failed")
    );
}

#[tokio::test]
async fn second_action_is_busy() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "running");
    task(&fake, running());
    let id = add(&server, &admin, &fake, None).await;
    act_well(&admin, id, "reboot").await;
    for action in ["shutdown", "stop", "reboot"] {
        let (status, body) = act(&admin, id, action, json!({})).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (409, &json!("guest_busy"))
        );
    }
}

#[tokio::test]
async fn forced_stop_overrules_a_shutdown() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "running");
    task(&fake, running());
    let id = add(&server, &admin, &fake, None).await;
    let first = act_well(&admin, id, "shutdown").await;
    wait(&server, first, step("running")).await;
    let second = act_well(&admin, id, "stop").await;
    wait(&server, second, step("running")).await;
    let requests = fake.requests();
    assert_eq!(
        requests
            .iter()
            .rfind(|one| one.method == "POST")
            .unwrap()
            .body,
        "overrule-shutdown=1"
    );
}

#[tokio::test]
async fn actions_need_the_right_state() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "running");
    let id = add(&server, &admin, &fake, None).await;
    let (status, body) = act(&admin, id, "start", json!({})).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("already_running"))
    );
    // The state is read again first, so a change made elsewhere counts.
    guest(&fake, "stopped");
    for action in ["shutdown", "stop", "reboot"] {
        let (status, body) = act(&admin, id, action, json!({})).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (409, &json!("not_running"))
        );
    }
    assert!(sent(&fake).is_empty());
}

#[tokio::test]
async fn restart_follows_the_same_task() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    task(&fake, running());
    let id = add(&server, &admin, &fake, None).await;
    let started = act_well(&admin, id, "start").await;
    wait(&server, started, step("running")).await;
    let server = server.restart().await;
    wait(&server, started, step("running")).await;
    task(&fake, ended("WARNINGS: 1"));
    let found = wait(&server, started, step("done")).await;
    assert_eq!(found["outcome"], "warning");
    assert_eq!(sent(&fake), ["start"]);
}

#[tokio::test]
async fn restart_never_sends_twice() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    // Proxmox gets the request, and Rookery stops before the answer.
    let path = format!("{LXC}/102/status/start");
    fake.respond_after(Duration::from_secs(20), "POST", &path, 200, json!(UPID));
    let id = add(&server, &admin, &fake, None).await;
    let started = act_well(&admin, id, "start").await;
    while sent(&fake).is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let server = server.restart().await;
    let found = wait(&server, started, step("done")).await;
    assert_eq!(
        (&found["outcome"], &found["reason"]),
        (&json!("unknown"), &json!("interrupted"))
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(sent(&fake), ["start"]);
}

#[tokio::test]
async fn start_wakes_the_node_first() {
    let socket = listen_for_wake().await;
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    task(&fake, ended("OK"));
    let id = add(&server, &admin, &fake, Some("02:00:00:00:00:01")).await;
    off(&admin, &fake, id).await;
    let started = act_well(&admin, id, "start").await;
    assert!(woken(&socket).await);
    assert_eq!(job(&server, started)["step"], "waiting_for_node");
    assert!(sent(&fake).is_empty());
    fake.resume().await;
    let found = wait(&server, started, step("done")).await;
    assert_eq!(found["outcome"], "ok");
    assert_eq!(sent(&fake), ["start"]);
}

#[tokio::test]
async fn asking_needs_a_yes() {
    let socket = listen_for_wake().await;
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    let id = add(&server, &admin, &fake, Some("02:00:00:00:00:01")).await;
    off(&admin, &fake, id).await;
    assert_eq!(
        admin.get("/api/settings").await.1,
        json!({ "node_off": "ask" })
    );
    let (status, body) = act(&admin, id, "start", json!({})).await;
    assert_eq!((status, &body["error"]["code"]), (409, &json!("node_off")));
    assert!(!woken(&socket).await);
}

#[tokio::test]
async fn never_sends_no_wake_up_packet() {
    let socket = listen_for_wake().await;
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    let id = add(&server, &admin, &fake, Some("02:00:00:00:00:01")).await;
    off(&admin, &fake, id).await;
    when_off(&admin, "never").await;
    let (status, body) = act(&admin, id, "start", json!({ "turn_on_node": true })).await;
    assert_eq!((status, &body["error"]["code"]), (409, &json!("node_off")));
    assert!(!woken(&socket).await);
}

#[tokio::test]
async fn automatic_needs_no_yes() {
    let socket = listen_for_wake().await;
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    let id = add(&server, &admin, &fake, Some("02:00:00:00:00:01")).await;
    off(&admin, &fake, id).await;
    let mut events = admin.events().await;
    when_off(&admin, "automatic").await;
    while events.next_of("settings").await.unwrap()["node_off"] != "automatic" {}
    assert_eq!(act(&admin, id, "start", json!({})).await.0, 202);
    assert!(woken(&socket).await);
}

#[tokio::test]
async fn node_without_mac_is_refused_at_once() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    let id = add(&server, &admin, &fake, None).await;
    off(&admin, &fake, id).await;
    let (status, body) = act(&admin, id, "start", json!({ "turn_on_node": true })).await;
    assert_eq!((status, &body["error"]["code"]), (422, &json!("no_mac")));
    // Nothing else can be done to a guest whose node is off.
    let (status, body) = act(&admin, id, "stop", json!({})).await;
    assert_eq!((status, &body["error"]["code"]), (409, &json!("node_off")));
    assert!(server.state.jobs.snapshot().is_empty());
}

#[tokio::test]
async fn guest_that_started_by_itself_is_not_started() {
    let _socket = listen_for_wake().await;
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    let id = add(&server, &admin, &fake, Some("02:00:00:00:00:01")).await;
    off(&admin, &fake, id).await;
    let started = act_well(&admin, id, "start").await;
    guest(&fake, "running");
    fake.resume().await;
    let found = wait(&server, started, step("done")).await;
    assert_eq!(found["outcome"], "ok");
    assert!(sent(&fake).is_empty());
}

#[tokio::test]
async fn guest_that_starts_by_itself_meanwhile_is_no_failure() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    task(&fake, running());
    let id = add(&server, &admin, &fake, None).await;
    let started = act_well(&admin, id, "start").await;
    wait(&server, started, step("running")).await;
    guest(&fake, "running");
    task(&fake, ended("CT 102 already running"));
    let found = wait(&server, started, step("done")).await;
    assert_eq!(found["outcome"], "ok");
}

#[tokio::test]
async fn node_that_stays_off_fails_after_5_minutes() {
    let _socket = listen_for_wake().await;
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    let id = add(&server, &admin, &fake, Some("02:00:00:00:00:01")).await;
    off(&admin, &fake, id).await;
    let started = act_well(&admin, id, "start").await;
    server.clock.advance(299);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(job(&server, started)["step"], "waiting_for_node");
    server.clock.advance(2);
    let found = wait(&server, started, step("done")).await;
    assert_eq!(
        (&found["outcome"], &found["reason"]),
        (&json!("failed"), &json!("node_timeout"))
    );
}

#[tokio::test]
async fn rookery_restart_keeps_waiting_for_the_node() {
    let _socket = listen_for_wake().await;
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    task(&fake, ended("OK"));
    let id = add(&server, &admin, &fake, Some("02:00:00:00:00:01")).await;
    off(&admin, &fake, id).await;
    let started = act_well(&admin, id, "start").await;
    let server = server.restart().await;
    wait(&server, started, step("waiting_for_node")).await;
    fake.resume().await;
    wait(&server, started, step("done")).await;
    assert_eq!(sent(&fake), ["start"]);
}

#[tokio::test]
async fn only_a_good_shutdown_is_stopped_by_user() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "running");
    task(&fake, ended("timeout"));
    let id = add(&server, &admin, &fake, None).await;
    let state = |server: &TestServer| {
        json!(server.state.guests.get(id, 102).ok().unwrap())["state"].clone()
    };
    let started = act_well(&admin, id, "shutdown").await;
    wait(&server, started, step("done")).await;
    guest(&fake, "stopped");
    while state(&server) == "running" {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(state(&server), "stopped");
    guest(&fake, "running");
    task(&fake, running());
    while state(&server) != "running" {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let started = act_well(&admin, id, "shutdown").await;
    wait(&server, started, step("running")).await;
    guest(&fake, "stopped");
    task(&fake, ended("OK"));
    wait(&server, started, step("done")).await;
    assert_eq!(state(&server), "stopped_by_user");
}

#[tokio::test]
async fn forgotten_task_is_unknown() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    fake.respond(
        "GET",
        &format!("/nodes/node-a/tasks/{UPID}/status"),
        500,
        json!("no such task"),
    );
    let id = add(&server, &admin, &fake, None).await;
    let started = act_well(&admin, id, "start").await;
    let found = wait(&server, started, step("done")).await;
    assert_eq!(
        (&found["outcome"], &found["reason"]),
        (&json!("unknown"), &json!("task_forgotten"))
    );
}

#[tokio::test]
async fn old_jobs_go_away() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    task(&fake, ended("bad"));
    let id = add(&server, &admin, &fake, None).await;
    let started = act_well(&admin, id, "start").await;
    wait(&server, started, step("done")).await;
    server.clock.advance(23 * 3600);
    assert_eq!(server.state.jobs.snapshot().len(), 1);
    let next = act_well(&admin, id, "start").await;
    server.clock.advance(2 * 3600);
    wait(&server, next, step("done")).await;
    act_well(&admin, id, "start").await;
    assert_eq!(job(&server, started), Value::Null);
    // A removed node takes its jobs away.
    let path = format!("/api/nodes/{id}");
    assert_eq!(admin.send(Method::DELETE, &path, Value::Null).await.0, 204);
    assert!(server.state.jobs.snapshot().is_empty());
}

fn snapshots(fake: &FakePve) {
    let path = format!("{LXC}/102/snapshot");
    fake.respond("POST", &path, 200, json!(UPID));
    fake.respond("DELETE", &format!("{path}/before"), 200, json!(UPID));
    fake.respond("POST", &format!("{path}/before/rollback"), 200, json!(UPID));
}

#[tokio::test]
async fn snapshots_are_listed_made_and_deleted() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    snapshots(&fake);
    task(&fake, ended("OK"));
    let id = add(&server, &admin, &fake, None).await;
    let url = format!("/api/nodes/{id}/guests/102/snapshots");
    let (status, body) = admin.get(&url).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["supported"], true);
    assert_eq!(body["snapshots"][0]["name"], "snapshot-2");
    assert_eq!(body["snapshots"][1]["name"], "snapshot-1");
    let new = json!({ "name": "before", "description": "a <b>", "memory": false });
    let (status, made) = admin.send(Method::POST, &url, new).await;
    assert_eq!(
        (status, &made["action"], &made["detail"]),
        (202, &json!("snapshot_create"), &json!("before"))
    );
    wait(&server, made["id"].as_i64().unwrap(), step("done")).await;
    let (status, gone) = admin
        .send(Method::DELETE, &format!("{url}/before"), Value::Null)
        .await;
    assert_eq!((status, &gone["action"]), (202, &json!("snapshot_delete")));
    wait(&server, gone["id"].as_i64().unwrap(), step("done")).await;
    let feature = json!({ "hasFeature": 0 });
    fake.respond("GET", &format!("{LXC}/102/feature"), 200, feature);
    assert_eq!(admin.get(&url).await.1["supported"], false);
}

#[tokio::test]
async fn rollback_restarts_what_was_running() {
    for (state, start) in [("running", "start=1"), ("stopped", "start=0")] {
        let (server, fake) = (TestServer::start().await, FakePve::start().await);
        let admin = server.set_up().await;
        guest(&fake, state);
        snapshots(&fake);
        task(&fake, ended("OK"));
        let id = add(&server, &admin, &fake, None).await;
        let url = format!("/api/nodes/{id}/guests/102/snapshots/before/rollback");
        let (status, made) = admin.send(Method::POST, &url, json!({})).await;
        assert_eq!(status, 202, "{made}");
        let made = wait(&server, made["id"].as_i64().unwrap(), step("done")).await;
        assert_eq!(made["outcome"], "ok");
        let requests = fake.requests();
        let sent = requests.iter().find(|one| one.method == "POST").unwrap();
        assert_eq!(sent.body, start);
    }
}

#[tokio::test]
async fn bad_snapshot_name_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "stopped");
    let id = add(&server, &admin, &fake, None).await;
    let url = format!("/api/nodes/{id}/guests/102/snapshots");
    for name in ["", "a", "1st", "current", "a b", "a/b", &"a".repeat(41)] {
        let new = json!({ "name": name, "description": "", "memory": false });
        let (status, body) = admin.send(Method::POST, &url, new).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (422, &json!("snapshot_name")),
            "{name}"
        );
    }
    let (status, _) = admin
        .send(
            Method::POST,
            &format!("{url}/a%2F..%2Fb/rollback"),
            json!({}),
        )
        .await;
    assert_eq!(status, 422);
    assert!(server.state.jobs.snapshot().is_empty());
}

#[tokio::test]
async fn node_that_never_returns_ends_the_action() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "running");
    task(&fake, running());
    let id = add(&server, &admin, &fake, None).await;
    let started = act_well(&admin, id, "reboot").await;
    wait(&server, started, step("running")).await;
    off(&admin, &fake, id).await;
    server.clock.advance(890);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(job(&server, started)["step"], "running");
    server.clock.advance(20);
    let found = wait(&server, started, step("done")).await;
    assert_eq!(
        (&found["outcome"], &found["reason"]),
        (&json!("unknown"), &json!("node_lost"))
    );
}

#[tokio::test]
async fn action_that_was_not_sent_has_failed() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    guest(&fake, "running");
    let id = add(&server, &admin, &fake, None).await;
    // The list is slow, and meanwhile the node stops answering well.
    let list = json!([{ "vmid": 102, "name": "guest-102", "status": "running", "uptime": 5 }]);
    fake.respond_after(Duration::from_millis(500), "GET", LXC, 200, list);
    let lose = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        fake.fail_all(401, "no");
    };
    let (started, ()) = tokio::join!(act_well(&admin, id, "shutdown"), lose);
    let found = wait(&server, started, step("done")).await;
    assert_eq!(
        (&found["outcome"], &found["reason"]),
        (&json!("failed"), &json!("node_off"))
    );
    assert!(sent(&fake).is_empty());
}
