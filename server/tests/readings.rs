mod support;

use std::time::Duration;

use reqwest::Method;
use rookery::pve::GuestKind;
use rookery::readings::Readings;
use rusqlite::Connection;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, Events, TestServer, node_input};

const STATUS: &str = "/nodes/node-a/status";
const STORAGE: &str = "/nodes/node-a/storage";

async fn add(admin: &Admin<'_>, fake: &FakePve, name: &str) -> i64 {
    let mut input = node_input(fake);
    input["name"] = json!(name);
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
    assert_eq!(status, 201, "{body}");
    body["node"]["id"].as_i64().unwrap()
}

/// Waits for readings of the node that satisfy `wanted`.
async fn readings(events: &mut Events, id: i64, wanted: impl Fn(&Value) -> bool) -> Value {
    let search = async {
        loop {
            let event = events.next_of("readings").await.unwrap();
            if event["node_id"] == id && wanted(&event["readings"]) {
                return event["readings"].clone();
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), search)
        .await
        .expect("no such readings")
}

fn has_slow(readings: &Value) -> bool {
    readings["slow"].is_object()
}

fn known(server: &TestServer, id: i64) -> Option<Readings> {
    let all = server.state.poller.readings();
    let found = all.into_iter().find(|(node, ..)| *node == id)?;
    found.2.map(|readings| (*readings).clone())
}

#[tokio::test]
async fn readings_follow_the_poll() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A").await;
    let mut events = admin.events().await;
    let found = readings(&mut events, id, has_slow).await;
    assert_eq!(found["at"], 1_800_000_000_i64);
    assert_eq!((&found["cpu"], &found["cores"]), (&json!(0.05), &json!(4)));
    assert_eq!(found["memory_total"], 8_000_000_000_i64);
    assert_eq!(found["root_used"], 20_000_000_000_i64);
    let slow = &found["slow"];
    assert_eq!(slow["storages"][1]["name"], "local-lvm");
    assert_eq!(slow["guests"][1]["name"], "guest-102");
    assert_eq!(slow["net_in"], 1559.5);
    // The next poll brings the new value.
    let status = json!({ "uptime": 9, "cpu": 0.75, "cpuinfo": { "cpus": 4 } });
    fake.respond("GET", STATUS, 200, status);
    readings(&mut events, id, |found| found["cpu"] == 0.75).await;
}

#[tokio::test]
async fn hanging_storage_does_not_delay_the_status() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    fake.respond_after(Duration::from_secs(20), "GET", STORAGE, 200, json!([]));
    let id = add(&admin, &fake, "A").await;
    let quick = async {
        let mut events = admin.events().await;
        let first = readings(&mut events, id, |_| true).await;
        assert_eq!(first["cpu"], 0.05);
        let status = json!({ "uptime": 9, "cpu": 0.5 });
        fake.respond("GET", STATUS, 200, status);
        readings(&mut events, id, |found| found["cpu"] == 0.5).await;
    };
    tokio::time::timeout(Duration::from_millis(1000), quick)
        .await
        .unwrap();
    assert_eq!(admin.node(id).await["view"]["state"], "online");
}

#[tokio::test]
async fn last_values_survive_a_restart() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A").await;
    let mut events = admin.events().await;
    readings(&mut events, id, has_slow).await;
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    let before = known(&server, id).unwrap();
    let server = server.restart().await;
    let mut after = None;
    while after.is_none() {
        tokio::time::sleep(Duration::from_millis(5)).await;
        after = known(&server, id);
    }
    let after = after.unwrap();
    assert_eq!(after, before);
    let slow = after.slow.unwrap();
    assert_eq!(slow.guests.unwrap()[1].kind, GuestKind::Container);
}

#[tokio::test]
async fn failed_storage_keeps_the_old_value() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A").await;
    let mut events = admin.events().await;
    readings(&mut events, id, has_slow).await;
    fake.respond("GET", STORAGE, 500, json!("no disk"));
    fake.respond("GET", "/nodes/node-a/qemu", 200, json!([]));
    server.clock.advance(100);
    let guests = |found: &Value| found["slow"]["guests"].as_array().unwrap().len();
    let found = readings(&mut events, id, |found| guests(found) == 2).await;
    assert_eq!(found["slow"]["storages"].as_array().unwrap().len(), 2);
    // What still answers is not made to look old.
    assert_eq!(found["slow"]["storages_at"], 1_800_000_000_i64);
    assert!(found["slow"]["guests_at"].as_i64().unwrap() > 1_800_000_000);
    assert!(found["slow"]["net_at"].as_i64().unwrap() > 1_800_000_000);
}

#[tokio::test]
async fn storage_that_was_never_read_is_unknown() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    fake.respond("GET", STORAGE, 500, json!("no disk"));
    let id = add(&admin, &fake, "A").await;
    let mut events = admin.events().await;
    let found = readings(&mut events, id, has_slow).await;
    assert_eq!(found["slow"]["storages"], Value::Null);
    assert!(found["slow"]["guests"].is_array());
}

#[tokio::test]
async fn removed_node_leaves_no_readings() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A").await;
    let mut events = admin.events().await;
    readings(&mut events, id, has_slow).await;
    let url = format!("/api/nodes/{id}");
    assert_eq!(admin.send(Method::DELETE, &url, Value::Null).await.0, 204);
    assert!(server.state.poller.readings().is_empty());
    let rows = server.state.db.call(|connection| {
        let sql = "SELECT count(*) FROM readings";
        Ok(connection.query_row(sql, [], |row| row.get::<_, i64>(0))?)
    });
    assert_eq!(rows.await.unwrap(), 0);
}

#[tokio::test]
async fn another_address_starts_without_readings() {
    let server = TestServer::start().await;
    let (old, new) = (FakePve::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &old, "A").await;
    let mut events = admin.events().await;
    readings(&mut events, id, has_slow).await;
    new.respond_after(Duration::from_secs(20), "GET", STATUS, 200, json!({}));
    let url = format!("/api/nodes/{id}");
    assert_eq!(admin.send(Method::PUT, &url, node_input(&new)).await.0, 200);
    assert_eq!(known(&server, id), None);
    readings(&mut events, id, Value::is_null).await;
}

#[tokio::test]
async fn events_send_every_reading_first() {
    let server = TestServer::start().await;
    let (first, second) = (FakePve::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let ids = [
        add(&admin, &first, "A").await,
        add(&admin, &second, "B").await,
    ];
    let mut events = admin.events().await;
    for id in ids {
        readings(&mut events, id, has_slow).await;
    }
    first.stop();
    second.stop();
    for id in ids {
        admin
            .wait_for(id, |entry| entry["view"]["state"] == "off")
            .await;
    }
    // Nothing changes now, so these come only because the page has just connected.
    let mut events = admin.events().await;
    let mut found = [
        events.next_of("readings").await.unwrap()["node_id"].clone(),
        events.next_of("readings").await.unwrap()["node_id"].clone(),
    ];
    found.sort_by_key(|id| id.as_i64());
    assert_eq!(found, ids.map(|id| json!(id)));
}

#[tokio::test]
async fn busy_stream_still_ends_after_logout() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A").await;
    let mut events = admin.events().await;
    readings(&mut events, id, |_| true).await;
    admin.send(Method::POST, "/api/logout", Value::Null).await;
    let end = async { while events.next_name().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(3), end)
        .await
        .unwrap();
}

#[tokio::test]
async fn missing_privileges_go_away_when_fixed() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A").await;
    let permissions = |privileges: Value| json!({ "/": privileges });
    let fixture = include_str!("fixtures/pve/permissions.json");
    let mut all = serde_json::from_str::<Value>(fixture).unwrap()["/"].clone();
    all.as_object_mut().unwrap().remove("Datastore.Audit");
    fake.respond("GET", "/access/permissions", 200, permissions(all.clone()));
    let entry = admin
        .wait_for(id, |entry| entry["missing_privileges"] != json!([]))
        .await;
    assert_eq!(
        entry["missing_privileges"],
        json!([{ "path": "/storage", "privilege": "Datastore.Audit" }])
    );
    all["Datastore.Audit"] = json!(1);
    fake.respond("GET", "/access/permissions", 200, permissions(all));
    admin
        .wait_for(id, |entry| entry["missing_privileges"] == json!([]))
        .await;
}

#[tokio::test]
async fn migrates_a_stage_1_database() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (cookie, id) = (admin.cookie.clone(), add(&admin, &fake, "A").await);
    let path = server.dir.path().join("rookery.db");
    // Back to what stage 1 wrote.
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch("DROP TABLE readings; DROP TABLE updates;")
        .unwrap();
    connection.pragma_update(None, "user_version", 1).unwrap();
    drop(connection);
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    assert_eq!(admin.node(id).await["node"]["name"], "A");
    let mut events = admin.events().await;
    readings(&mut events, id, has_slow).await;
}
