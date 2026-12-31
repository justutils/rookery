mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};

const PENDING: &str = "/nodes/node-a/apt/update";
const TASKS: &str = "/nodes/node-a/tasks";

const HISTORY: &str = "/nodes/node-a/apt/history";
const TRANSACTION: &str = "/nodes/node-a/apt/transaction-changelogs";
const LOG: &str = "/nodes/node-a/apt/termlog";

/// A node whose token can read everything about packages, or an older one.
async fn node_with(version: &str) -> FakePve {
    let fake = FakePve::start().await;
    let text = include_str!("fixtures/pve/node-status.json");
    let mut status: Value = serde_json::from_str(text).unwrap();
    status["pveversion"] = json!(format!("pve-manager/{version}/0123456789abcdef"));
    fake.respond("GET", "/nodes/node-a/status", 200, status);
    let read = |text| serde_json::from_str::<Value>(text).unwrap();
    let history = read(include_str!("fixtures/pve/apt-history.json"));
    let changes = read(include_str!("fixtures/pve/apt-changelogs.json"));
    fake.respond("GET", HISTORY, 200, history);
    fake.respond("GET", TRANSACTION, 200, changes);
    fake.respond("GET", LOG, 200, json!("Setting up <b>bash</b> ...\n"));
    if version == "9.2.30" {
        let reason = "Permission check failed (/nodes/node-a, Sys.Modify)";
        fake.respond("GET", PENDING, 403, json!(reason));
    }
    fake
}

async fn add(admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    body["node"]["id"].as_i64().unwrap()
}

async fn wait_for(admin: &Admin<'_>, wanted: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..500 {
        last = admin.get("/api/updates").await.1;
        if wanted(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("still {last}");
}

fn checked(end: i64) -> Value {
    json!([{ "upid": "x", "type": "aptupdate", "id": "", "user": "root@pam",
             "starttime": end - 5, "endtime": end, "status": "OK" }])
}

#[tokio::test]
async fn lists_updates_with_versions() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    assert_eq!(server.get("/api/updates").await.status(), 401);
    let admin = server.set_up().await;
    fake.respond("GET", TASKS, 200, checked(1_799_990_000));
    let id = add(&admin, &fake).await;
    let list = wait_for(&admin, |list| list[0].is_object()).await;
    let node = &list[0];
    assert_eq!(node["node_id"], id);
    assert_eq!(node["read_at"], 1_800_000_000_i64);
    assert_eq!(node["checked_at"], 1_799_990_000_i64);
    assert_eq!(node["waiting_kernel"], Value::Null);
    let bash = json!({ "name": "bash", "title": "", "old": "5.2.37-2",
                       "new": "5.2.37-2+deb13u1", "origin": "Debian" });
    assert_eq!(node["packages"][0], bash);
    assert_eq!(node["packages"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn off_node_keeps_its_updates() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let cookie = admin.cookie.clone();
    add(&admin, &fake).await;
    let before = wait_for(&admin, |list| list[0].is_object()).await;
    fake.stop();
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    let after = wait_for(&admin, |list| list[0].is_object()).await;
    assert_eq!(after, before);
}

#[tokio::test]
async fn never_checked_is_not_zero() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    fake.respond("GET", TASKS, 200, json!([]));
    fake.respond("GET", PENDING, 200, json!([]));
    add(&admin, &fake).await;
    let list = wait_for(&admin, |list| list[0].is_object()).await;
    assert_eq!(list[0]["checked_at"], Value::Null);
    assert_eq!(list[0]["packages"], json!([]));
}

#[tokio::test]
async fn updates_are_read_again_after_a_reboot() {
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    fake.respond("GET", PENDING, 200, json!([]));
    fake.resume().await;
    wait_for(&admin, |list| list[0]["packages"] == json!([])).await;
}

#[tokio::test]
async fn failed_read_keeps_the_old_list() {
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let before = wait_for(&admin, |list| list[0].is_object()).await;
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    fake.respond("GET", PENDING, 500, json!("locked"));
    fake.forget_requests();
    server.clock.advance(100);
    fake.resume().await;
    while !fake
        .requests()
        .iter()
        .any(|request| request.path == PENDING)
    {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(admin.get("/api/updates").await.1, before);
}

#[tokio::test]
async fn event_has_no_packages() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    assert_eq!(events.next_of("updates").await.unwrap(), json!([]));
    let id = add(&admin, &fake).await;
    let list = events.next_of("updates").await.unwrap();
    assert_eq!(
        (&list[0]["node_id"], &list[0]["count"]),
        (&json!(id), &json!(3))
    );
    assert_eq!(list[0].get("packages"), None);
}

#[tokio::test]
async fn nothing_is_asked_to_refresh() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    assert!(
        fake.requests()
            .iter()
            .all(|request| request.method == "GET")
    );
}

#[tokio::test]
async fn history_is_read() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let path = format!("/api/nodes/{id}/update-history");
    assert_eq!(server.get(&path).await.status(), 401);
    wait_for(&admin, |list| list[0].is_object()).await;
    let (status, list) = admin.get(&path).await;
    assert_eq!(status, 200, "{list}");
    let first = json!({ "start": 1_799_990_000, "index": 1, "end": null, "running": false,
        "error": "Sub-process /usr/bin/dpkg returned an error code (1)",
        "command": "apt-get dist-upgrade",
        "packages": [{ "name": "pve-manager", "action": "upgrade",
                       "old": "9.2.30", "new": "9.2.31" }] });
    assert_eq!(list[0], first);
    assert_eq!(list[1]["index"], 0);
    assert_eq!(list[1]["end"], 1_799_900_060);
    assert_eq!(list[1]["packages"][1]["old"], Value::Null);
}

#[tokio::test]
async fn changes_of_a_transaction() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    let base = format!("/api/nodes/{id}/update-history/1799990000/1");
    let (status, list) = admin.get(&format!("{base}/changes")).await;
    assert_eq!(status, 200, "{list}");
    assert_eq!(list[0]["source"], "example");
    assert_eq!(list[0]["packages"].as_array().unwrap().len(), 2);
    let entry = json!({ "version": "1.0-1", "date": "Mon, 05 Jan 2026 10:00:00 +0100",
                        "urgency": "medium", "text": "  * a new format" });
    assert_eq!(list[0]["entries"][0], entry);
    assert_eq!(list[0]["cut"], false);
    assert_eq!(list[1]["source"], Value::Null);
    assert_eq!(list[1]["error"], "the changelog is missing");
    let asked = fake.requests();
    let asked = asked.iter().find(|request| request.path == TRANSACTION);
    assert_eq!(asked.unwrap().query, "start-time=1799990000&start-index=1");

    let (status, log) = admin.get(&format!("{base}/log")).await;
    let expected = json!({ "text": "Setting up <b>bash</b> ...\n", "cut": false });
    assert_eq!((status, log), (200, expected));
    let asked = fake.requests();
    let asked = asked.iter().find(|request| request.path == LOG).unwrap();
    assert_eq!(
        asked.query,
        "start-time=1799990000&start-index=1&format=plain"
    );
    fake.respond("GET", LOG, 403, json!("Permission check failed"));
    let (status, body) = admin.get(&format!("{base}/log")).await;
    assert_eq!(
        (status, body["error"]["code"].clone()),
        (403, json!("missing_privilege"))
    );
}

#[tokio::test]
async fn old_node_has_no_history() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.30").await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    for end in ["", "/1799990000/1/changes", "/1799990000/1/log"] {
        let (status, body) = admin
            .get(&format!("/api/nodes/{id}/update-history{end}"))
            .await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (409, &json!("updates_too_old"))
        );
    }
    let asked = fake.requests();
    let new = [HISTORY, TRANSACTION, LOG];
    assert!(
        !asked
            .iter()
            .any(|request| new.contains(&request.path.as_str()))
    );
}

#[tokio::test]
async fn old_node_does_not_tell_its_list() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.30").await);
    let admin = server.set_up().await;
    fake.respond("GET", TASKS, 200, checked(1_799_990_000));
    let mut events = admin.events().await;
    events.next_of("updates").await.unwrap();
    add(&admin, &fake).await;
    let list = wait_for(&admin, |list| list[0].is_object()).await;
    assert_eq!(list[0]["list_needs_root"], true);
    assert_eq!(list[0]["listed_at"], Value::Null);
    assert_eq!(list[0]["packages"], json!([]));
    assert_eq!(list[0]["checked_at"], 1_799_990_000);
    let event = events.next_of("updates").await.unwrap();
    assert_eq!(event[0]["list_needs_root"], true);

    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    add(&admin, &fake).await;
    let list = wait_for(&admin, |list| list[0].is_object()).await;
    assert_eq!(list[0]["list_needs_root"], false);
}

#[tokio::test]
async fn long_changes_are_cut() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let entry = |text: &str| json!({ "package": "a", "version": "1", "distributions": "x", "changes": text });
    let source = |entries: Vec<Value>| json!({ "source": "a", "packages": [], "entries": entries });
    let many = source(vec![entry("x"); 201]);
    let long = source(vec![
        entry("first"),
        entry(&"\u{e8}".repeat(40_000)),
        entry("last"),
    ]);
    let fits = source(vec![entry("x"); 200]);
    fake.respond("GET", TRANSACTION, 200, json!([many, long, fits]));
    fake.respond(
        "GET",
        LOG,
        200,
        json!(format!("start\n{}end", "0123456789\n".repeat(100_000))),
    );
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    let base = format!("/api/nodes/{id}/update-history/1799990000/1");
    let list = admin.get(&format!("{base}/changes")).await.1;
    let shape = |index: usize| {
        let source = &list[index];
        (
            source["entries"].as_array().unwrap().len(),
            source["cut"] == true,
        )
    };
    assert_eq!(
        (shape(0), shape(1), shape(2)),
        ((200, true), (2, true), (200, false))
    );
    let kept = list[1]["entries"][1]["text"].as_str().unwrap().len();
    assert!(kept > 60_000 && kept <= 64 * 1024, "{kept}");
    let log = admin.get(&format!("{base}/log")).await.1;
    let text = log["text"].as_str().unwrap();
    assert!(log["cut"] == true && text.len() <= 1024 * 1024);
    assert!(text.starts_with("0123456789\n") && text.ends_with("end"));
}
