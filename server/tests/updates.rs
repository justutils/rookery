mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, Events, TestServer, node_input};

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
    let release = json!({ "version": version, "release": "9.2", "repoid": "x" });
    fake.respond("GET", "/version", 200, release);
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

/// A node can say anything, and every page gets it.
#[tokio::test]
async fn long_texts_of_a_node_are_cut() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let_root_check(&fake);
    let long = "\u{e8}".repeat(100_000);
    let changed =
        json!({ "package": long, "action": long, "old-version": long, "new-version": long });
    let entry = json!({ "package": "a", "version": long, "date": long, "distributions": "x", "changes": "y".repeat(60_000) });
    let source =
        json!({ "source": long, "packages": [changed], "entries": [entry], "error": long });
    fake.respond("GET", TRANSACTION, 200, json!(vec![source; 9]));
    let many = vec![json!({ "source": "a", "packages": [], "entries": [entry_of(60_000)] }); 100];
    let run = json!({ "start-time": 1_799_990_000, "command-line": long, "error": long, "packages": [changed] });
    fake.respond("GET", "/nodes/node-a/apt/history", 200, json!([run]));
    let package = json!({ "Package": long, "Title": long, "OldVersion": long, "Version": long, "Origin": long });
    fake.respond("GET", PENDING, 200, json!([package]));
    let failed = json!({ "status": "stopped", "exitstatus": long });
    fake.respond("root GET", REFRESHED, 200, failed);
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    let size = |body: &Value| body.to_string().len();
    let base = format!("/api/nodes/{id}/update-history");
    let list = admin.get("/api/updates").await.1;
    assert!(size(&list) < 30_000, "{}", size(&list));
    let history = admin.get(&base).await.1;
    assert!(size(&history) < 30_000, "{}", size(&history));
    let path = format!("{base}/1799990000/1/changes");
    let changes = admin.get(&path).await.1;
    assert!(size(&changes) < 9 * 100_000, "{}", size(&changes));
    fake.respond("GET", TRANSACTION, 200, json!(many));
    let changes = admin.get(&path).await.1;
    assert!(size(&changes) < 5 * 1024 * 1024, "{}", size(&changes));
    assert_eq!(changes.as_array().unwrap().len(), 100);
    assert_eq!(changes[0]["cut"], false);
    assert_eq!(changes[99]["cut"], true);
    let mut events = admin.events().await;
    assert_eq!(check(&admin, id, proof()).await.0, 202);
    let done = event(&mut events, |node| node["check"]["state"] == "failed").await;
    assert!(size(&done) < 5_000, "{}", size(&done));
}

fn entry_of(length: usize) -> Value {
    json!({ "package": "a", "version": "1", "distributions": "x", "changes": "y".repeat(length) })
}

const REFRESH: &str = "UPID:node-a:0000000A:00000001:6B49D200:aptupdate::root@pam:";
const REFRESHED: &str =
    "/nodes/node-a/tasks/UPID:node-a:0000000A:00000001:6B49D200:aptupdate::root@pam:/status";
const PENDING_CHANGES: &str = "/nodes/node-a/apt/update-changelogs";
const ROOT: &str = "root password of the node";

/// What only root can do on a node, which finds one update.
fn let_root_check(fake: &FakePve) {
    fake.set_root(ROOT, None);
    fake.respond("root POST", PENDING, 200, json!(REFRESH));
    fake.respond(
        "root GET",
        REFRESHED,
        200,
        json!({ "status": "stopped", "exitstatus": "OK" }),
    );
    let list = json!([{ "Package": "example", "OldVersion": "1", "Version": "2", "Origin": "x" }]);
    fake.respond("root GET", PENDING, 200, list);
    let changes = include_str!("fixtures/pve/apt-changelogs.json");
    let changes = serde_json::from_str(changes).unwrap();
    fake.respond("root GET", PENDING_CHANGES, 200, changes);
}

async fn check(admin: &Admin<'_>, id: i64, body: Value) -> (u16, Value) {
    let path = format!("/api/nodes/{id}/updates/check");
    let (status, body) = admin.send(Method::POST, &path, body).await;
    (status, body["error"]["code"].clone())
}

fn proof() -> Value {
    json!({ "proof": { "password": ROOT } })
}

/// The state of the check in the next event that `wanted` accepts.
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

#[tokio::test]
async fn check_reads_everything() {
    for version in ["9.2.30", "9.2.31"] {
        let (server, fake) = (TestServer::start().await, node_with(version).await);
        let admin = server.set_up().await;
        let_root_check(&fake);
        let id = add(&admin, &fake).await;
        wait_for(&admin, |list| list[0].is_object()).await;
        let changes = format!("/api/nodes/{id}/updates/changes");
        assert_eq!(admin.get(&changes).await.1["error"]["code"], "not_checked");
        // The node lists the same afterwards.
        let list =
            json!([{ "Package": "example", "OldVersion": "1", "Version": "2", "Origin": "x" }]);
        if version == "9.2.31" {
            fake.respond("GET", PENDING, 200, list);
        }
        let mut events = admin.events().await;
        server.clock.advance(50);
        assert_eq!(check(&admin, id, proof()).await, (202, Value::Null));
        let done = event(&mut events, |node| {
            node["count"] == 1 && node["check"].is_null()
        })
        .await;
        assert_eq!(done["list_needs_root"], version == "9.2.30");
        assert_eq!(done["listed_at"], 1_800_000_050);
        let list = admin.get("/api/updates").await.1;
        assert_eq!(list[0]["packages"][0]["name"], "example");

        let asked = fake.requests();
        let asks = |method: &str, path: &str| {
            let asked = asked
                .iter()
                .filter(|one| one.method == method && one.path == path);
            asked.filter(|one| !one.cookie.is_empty()).count()
        };
        assert_eq!((asks("POST", PENDING), asks("GET", PENDING)), (1, 1));
        let (status, body) = admin.get(&changes).await;
        if version == "9.2.30" {
            assert_eq!((status, asks("GET", PENDING_CHANGES)), (404, 0));
        } else {
            assert_eq!((status, asks("GET", PENDING_CHANGES)), (200, 1));
            assert_eq!(body["packages_of"], 1_800_000_050);
            assert_eq!(body["list"][0]["source"], "example");
        }
    }
}

#[tokio::test]
async fn check_needs_the_password() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let_root_check(&fake);
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    let nothing = check(&admin, id, json!({})).await;
    assert_eq!(nothing, (403, json!("root_password_needed")));
    let wrong = json!({ "proof": { "password": "no" } });
    let wrong = check(&admin, id, wrong).await;
    assert_eq!(wrong, (403, json!("root_password_wrong")));
    fake.set_root(ROOT, Some((r#"{"totp":true}"#, "314159")));
    let code = check(&admin, id, proof()).await;
    assert_eq!(code, (403, json!("root_code_needed")));
    let asked = fake.requests();
    assert!(
        !asked
            .iter()
            .any(|one| one.method == "POST" && one.path != "/access/ticket")
    );
    // A failed one leaves the place free.
    fake.set_root(ROOT, None);
    assert_eq!(check(&admin, id, proof()).await.0, 202);
}

#[tokio::test]
async fn failed_check_says_why() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let_root_check(&fake);
    let failed = json!({ "status": "stopped", "exitstatus": "command 'apt-get update' failed: exit code 100" });
    fake.respond("root GET", REFRESHED, 200, failed);
    let id = add(&admin, &fake).await;
    let before = wait_for(&admin, |list| list[0].is_object()).await;
    let mut events = admin.events().await;
    assert_eq!(check(&admin, id, proof()).await.0, 202);
    let done = event(&mut events, |node| node["check"]["state"] == "failed").await;
    let message = done["check"]["message"].as_str().unwrap();
    assert!(message.contains("exit code 100"), "{message}");
    assert_eq!(admin.get("/api/updates").await.1, before);
}

#[tokio::test]
async fn one_check_at_a_time() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let_root_check(&fake);
    fake.respond("root GET", REFRESHED, 200, json!({ "status": "running" }));
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    let mut events = admin.events().await;
    assert_eq!(check(&admin, id, proof()).await.0, 202);
    event(&mut events, |node| node["check"]["state"] == "running").await;
    let second = check(&admin, id, proof()).await;
    assert_eq!(second, (409, json!("updates_busy")));
    let logins = fake.requests();
    let logins = logins.iter().filter(|one| one.path == "/access/ticket");
    assert_eq!(logins.count(), 1);
    // It is never over by itself: after 10 minutes nobody waits any more.
    server.clock.advance(601);
    let done = event(&mut events, |node| node["check"]["state"] == "failed").await;
    assert_eq!(done["check"]["message"], "");
    assert_eq!(check(&admin, id, proof()).await.0, 202);
}

#[tokio::test]
async fn changes_go_with_their_list() {
    let (server, mut fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let_root_check(&fake);
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    check(&admin, id, proof()).await;
    wait_for(&admin, |list| list[0]["packages"][0]["name"] == "example").await;
    let changes = format!("/api/nodes/{id}/updates/changes");
    // They are there before the new list is.
    assert_eq!(admin.get(&changes).await.0, 200);
    // The node lists something else the next time.
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    fake.resume().await;
    wait_for(&admin, |list| list[0]["packages"][0]["name"] == "bash").await;
    assert_eq!(admin.get(&changes).await.0, 404);
}

#[tokio::test]
async fn ticket_is_nowhere() {
    let (server, fake) = (TestServer::start().await, node_with("9.2.31").await);
    let admin = server.set_up().await;
    let_root_check(&fake);
    let id = add(&admin, &fake).await;
    wait_for(&admin, |list| list[0].is_object()).await;
    let (_, answer) = admin
        .send(
            Method::POST,
            &format!("/api/nodes/{id}/updates/check"),
            proof(),
        )
        .await;
    let list = wait_for(&admin, |list| list[0]["packages"][0]["name"] == "example").await;
    let mut seen = format!("{answer}{list}").into_bytes();
    for file in std::fs::read_dir(server.dir.path()).unwrap() {
        seen.extend(std::fs::read(file.unwrap().path()).unwrap());
    }
    for secret in [ROOT, "PVE:root@pam", support::fake_pve::CSRF] {
        let found = seen
            .windows(secret.len())
            .any(|part| part == secret.as_bytes());
        assert!(!found, "{secret}");
    }
}
