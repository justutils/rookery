mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};

const STATUS: &str = "/nodes/node-a/status";

async fn add(admin: &Admin<'_>, fake: &FakePve, name: &str, mode: &str) -> i64 {
    let mut input = node_input(fake);
    input["name"] = json!(name);
    input["mode"] = json!(mode);
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
    assert_eq!(status, 201, "{body}");
    body["node"]["id"].as_i64().unwrap()
}

fn is(state: &str) -> impl Fn(&Value) -> bool {
    move |entry| entry["view"]["state"] == state
}

#[tokio::test]
async fn shows_what_the_node_says() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A", "always").await;
    let entry = admin.wait_for(id, is("online")).await;
    assert_eq!(entry["uptime"], 1_036_800);
    assert_eq!(entry["pve_version"], "9.1.2");
    assert_eq!(entry["last_seen"], 1_800_000_000_i64);
    assert_eq!(entry["view"], json!({ "state": "online", "warning": null }));
}

#[tokio::test]
async fn slow_node_does_not_delay_others() {
    let server = TestServer::start().await;
    let (slow, fast) = (FakePve::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    slow.respond_after(Duration::from_secs(30), "GET", STATUS, 200, json!({}));
    let slow_id = add(&admin, &slow, "slow", "always").await;
    let fast_id = add(&admin, &fast, "fast", "always").await;
    let wait = admin.wait_for(fast_id, is("online"));
    // Rookery waits 5 seconds for the slow one.
    tokio::time::timeout(Duration::from_secs(3), wait)
        .await
        .unwrap();
    assert_eq!(admin.node(slow_id).await["view"]["state"], "checking");
}

#[tokio::test]
async fn on_demand_node_turns_off_and_back() {
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A", "on_demand").await;
    admin.wait_for(id, is("online")).await;
    fake.stop();
    let entry = admin.wait_for(id, is("off")).await;
    assert_eq!(entry["last_seen"], 1_800_000_000_i64);
    fake.resume().await;
    admin.wait_for(id, is("online")).await;
}

#[tokio::test]
async fn mode_change_applies_at_once() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A", "on_demand").await;
    admin.wait_for(id, is("online")).await;
    fake.stop();
    admin.wait_for(id, is("off")).await;

    let mut input = node_input(&fake);
    input["name"] = json!("Renamed");
    input["mode"] = json!("always");
    let object = input.as_object_mut().unwrap();
    object.remove("token_secret");
    object.remove("fingerprint");
    let url = format!("/api/nodes/{id}");
    assert_eq!(admin.send(Method::PUT, &url, input).await.0, 200);
    let entry = admin.node(id).await;
    assert_eq!(
        entry["view"],
        json!({ "state": "error", "reason": "unreachable" })
    );
    assert_eq!(entry["node"]["name"], "Renamed");
}

#[tokio::test]
async fn changed_certificate_is_an_error() {
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A", "on_demand").await;
    admin.wait_for(id, is("online")).await;
    fake.stop();
    fake.change_certificate();
    fake.resume().await;
    let entry = admin.wait_for(id, is("error")).await;
    assert_eq!(entry["view"]["problem"], "fingerprint_changed");
    assert_eq!(entry["view"]["message"], fake.fingerprint());
}

#[tokio::test]
async fn refused_token_is_an_error() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A", "on_demand").await;
    admin.wait_for(id, is("online")).await;
    fake.fail_all(401, "no such token");
    let entry = admin.wait_for(id, is("error")).await;
    assert_eq!(entry["view"]["problem"], "unauthorized");
}

#[tokio::test]
async fn nodes_are_polled_after_a_restart() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A", "always").await;
    let cookie = admin.cookie.clone();
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    admin.wait_for(id, is("online")).await;
}

#[tokio::test]
async fn removed_node_ignores_late_answer() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let slow = Duration::from_millis(300);
    fake.respond_after(slow, "GET", STATUS, 200, json!({ "uptime": 1 }));
    let id = add(&admin, &fake, "A", "always").await;
    while !fake.requests().iter().any(|request| request.path == STATUS) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let url = format!("/api/nodes/{id}");
    assert_eq!(admin.send(Method::DELETE, &url, Value::Null).await.0, 204);
    let mut changes = server.state.poller.subscribe();
    changes.borrow_and_update();
    tokio::time::sleep(slow * 2).await;
    assert!(!changes.has_changed().unwrap());
    assert_eq!(admin.get("/api/nodes").await.1, json!([]));
}

#[tokio::test]
async fn events_need_a_session() {
    let server = TestServer::start().await;
    assert_eq!(server.get("/api/events").await.status(), 401);
}

#[tokio::test]
async fn events_send_the_list_first_and_every_change() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    assert_eq!(events.next().await.unwrap(), json!([]));
    let id = add(&admin, &fake, "A", "always").await;
    loop {
        let list = events.next().await.unwrap();
        if list[0]["view"]["state"] == "online" {
            assert_eq!(list[0]["node"]["id"], id);
            break;
        }
    }
}

#[tokio::test]
async fn quiet_events_have_pings_that_the_page_can_see() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    events.next().await.unwrap();
    let next = tokio::time::timeout(Duration::from_secs(3), events.next_of("ping"));
    assert_eq!(next.await.unwrap(), Some(json!({})));
}

#[tokio::test]
async fn events_stop_after_logout() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    events.next().await.unwrap();
    assert_eq!(
        admin.send(Method::POST, "/api/logout", Value::Null).await.0,
        204
    );
    let end = tokio::time::timeout(Duration::from_secs(3), events.next());
    assert_eq!(end.await.unwrap(), None);
}

#[tokio::test]
async fn state_is_saved_before_the_event() {
    use rookery::state::{Event, Transition};

    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, "A", "on_demand").await;
    admin.wait_for(id, is("online")).await;
    let mut changes = server.state.poller.subscribe();
    changes.borrow_and_update();
    let poller = server.state.poller.clone();
    tokio::spawn(async move {
        let mut acting = poller.act(id).await.unwrap();
        acting.apply(Event::Requested(Transition::Stopping)).await;
    });
    changes.changed().await.unwrap();
    let saved = server.state.nodes.saved_state(id).await.unwrap();
    assert_eq!(
        saved.transition,
        Some((Transition::Stopping, 1_800_000_000))
    );
}
