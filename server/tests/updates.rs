mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};

const PENDING: &str = "/nodes/node-a/apt/update";
const TASKS: &str = "/nodes/node-a/tasks";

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
