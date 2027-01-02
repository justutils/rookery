mod support;

use reqwest::Method;
use serde_json::{Value, json};
use support::agent::{CARD, add, call, invite, joined, report, told};
use support::fake_pve::FakePve;
use support::{Admin, Events, TestServer};

const REPORT: &str = "agent\t1\nsystem\tdebian 13\nupdates\tyes\n\
    source\tapt\tPackages\tyes\nitem\tapt\topenssl\t3.0\t3.1\tsecurity\n\
    item\tapt\tbash\t5.1\t5.2\t\nitem\tapt\tbig\t1\t2\thand\n\
    source\tpihole\tPi-hole\tno\nerror\tpihole\tno answer\nreboot\n";

fn updates(id: i64) -> String {
    format!("/api/nodes/{id}/guests/102/updates")
}

/// The next news about the agents that is as wanted.
async fn news(events: &mut Events, wanted: impl Fn(&Value) -> bool) -> Value {
    let limit = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let all = tokio::time::timeout_at(limit, events.next_of("guest_updates"));
        let all = all.await.expect("no such news").unwrap();
        let first = all.as_array().unwrap().first().cloned().unwrap_or_default();
        if wanted(&first) {
            return first;
        }
    }
}

async fn with_agent(server: &TestServer, admin: &Admin<'_>, fake: &FakePve) -> (i64, String) {
    let id = add(admin, fake).await;
    let key = joined(server, &invite(admin, id).await).await;
    (id, key)
}

#[tokio::test]
async fn events_have_no_packages() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    let (id, key) = with_agent(&server, &admin, &fake).await;
    assert_eq!(admin.get(&updates(id)).await.0, 404);
    let empty = news(&mut events, |one| one["vmid"] == 102).await;
    assert_eq!(empty["checked_at"], Value::Null);
    report(&server, &key, REPORT).await;
    let one = news(&mut events, |one| one["checked_at"].is_number()).await;
    assert_eq!(one["node_id"], id);
    assert_eq!(
        (
            &one["count"],
            &one["security"],
            &one["updates_allowed"],
            &one["reboot"]
        ),
        (&json!(3), &json!(1), &json!(true), &json!(true))
    );
    assert_eq!(
        one["sources"],
        json!([
            { "name": "apt", "title": "Packages", "can_update": true, "count": 3, "security": 1,
              "by_hand": 1, "error": null },
            { "name": "pihole", "title": "Pi-hole", "can_update": false, "count": 0,
              "security": 0, "by_hand": 0, "error": "no answer" },
        ])
    );
    assert!(!one.to_string().contains("openssl"));
    let (status, all) = admin.get(&updates(id)).await;
    assert_eq!(
        (status, &all["sources"][0]["items"][0]["name"]),
        (200, &json!("openssl"))
    );
    let anonymous = server.get(&updates(id)).await;
    assert_eq!(anonymous.status(), 401);

    let cookie = admin.cookie.clone();
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    assert_eq!(admin.get(&updates(id)).await, (200, all));
}

#[tokio::test]
async fn check_is_given_once() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    let (id, key) = with_agent(&server, &admin, &fake).await;
    let check = format!("{}/check", updates(id));
    for _ in 0..2 {
        assert_eq!(admin.send(Method::POST, &check, Value::Null).await.0, 202);
    }
    news(&mut events, |one| one["checking"] == true).await;
    assert_eq!(told(&server, &key).await, "check");
    assert_eq!(told(&server, &key).await, "nothing");
    report(&server, &key, REPORT).await;
    news(&mut events, |one| one["checking"] == false).await;
    // It was asked, and nobody came for it.
    assert_eq!(admin.send(Method::POST, &check, Value::Null).await.0, 202);
    server.clock.advance(601);
    news(&mut events, |one| one["checking"] == false).await;
    assert_eq!(told(&server, &key).await, "nothing");

    fake.stop();
    admin
        .wait_for(id, |node| node["view"]["state"] != "online")
        .await;
    let (status, _) = admin.send(Method::POST, &check, Value::Null).await;
    assert_eq!(status, 409);
}

#[tokio::test]
async fn silent_agent() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    let (_, key) = with_agent(&server, &admin, &fake).await;
    news(&mut events, |one| one["silent"] == false).await;
    server.clock.advance(599);
    told(&server, &key).await;
    server.clock.advance(599);
    let (_, all) = admin.get("/api/guest-updates").await;
    assert_eq!(all[0]["silent"], false);
    server.clock.advance(2);
    // No call and no reading brings this news, only time.
    news(&mut events, |one| one["silent"] == true).await;
    told(&server, &key).await;
    news(&mut events, |one| one["silent"] == false).await;
    // A guest that is off has nothing to say.
    let off = json!([{ "vmid": 102, "name": "guest-102", "status": "stopped", "uptime": 0 }]);
    fake.respond("GET", "/nodes/node-a/lxc", 200, off);
    for _ in 0..200 {
        if !server.state.guests.get(1, 102).unwrap().status.running {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    server.clock.advance(3600);
    let (_, all) = admin.get("/api/guest-updates").await;
    assert_eq!(all[0]["silent"], false);
}

#[tokio::test]
async fn copy_is_shown() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    let (_, key) = with_agent(&server, &admin, &fake).await;
    let copy = call(&server, &key, "02:00:00:00:99:99", "ask", "").await;
    assert_eq!(copy.status(), 403);
    news(&mut events, |one| one["copy"] == true).await;
    told(&server, &key).await;
    server.clock.advance(601);
    news(&mut events, |one| one["copy"] == false).await;
    assert_eq!(call(&server, &key, CARD, "ask", "").await.status(), 200);
}

#[tokio::test]
async fn system_without_agent() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let config = json!({
        "digest": "x", "hostname": "guest-104", "ostype": "alpine",
        "net0": "name=eth0,bridge=vmbr0,hwaddr=02:00:00:00:01:04,ip=dhcp",
    });
    fake.respond("GET", "/nodes/node-a/lxc/104/config", 200, config);
    let id = add(&admin, &fake).await;
    let can =
        |vmid: u32| json!(server.state.guests.get(id, vmid).unwrap())["can_have_agent"].clone();
    for _ in 0..500 {
        if can(104) == false {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!((can(102), can(104)), (json!(true), json!(false)));
    let path = format!("/api/nodes/{id}/guests/104/agent");
    let (status, body) = admin.send(Method::POST, &path, Value::Null).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("agent_not_supported"))
    );
}

async fn view(server: &TestServer, id: i64) -> Value {
    for _ in 0..500 {
        // After a restart they are read from the database.
        if let Ok(guest) = server.state.guests.get(id, 102) {
            return json!(guest);
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no guest");
}

async fn labels(server: &TestServer, id: i64) -> Value {
    view(server, id).await["labels"].clone()
}

async fn choose(admin: &Admin<'_>, id: i64, chosen: Value) {
    let path = format!("/api/nodes/{id}/guests/102");
    let body = json!({ "mode": "on_demand", "chosen": chosen });
    let (status, view) = admin.send(Method::PUT, &path, body).await;
    assert_eq!((status, &view["chosen"]), (200, &chosen));
}

const WITH_DNS: &str = "agent\t1\nsystem\tdebian 13\nservice\tdns\n";

#[tokio::test]
async fn found_labels_warn() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = with_agent(&server, &admin, &fake).await;
    report(&server, &key, WITH_DNS).await;
    assert_eq!(labels(&server, id).await, json!(["dns"]));
    let (_, shown) = admin
        .get(&format!("/api/nodes/{id}/shutdown-preview"))
        .await;
    assert_eq!(shown["running"][1]["labels"], json!(["dns"]), "{shown}");
    // A guest that is off is still the DNS of the network, also after a restart.
    fake.stop();
    let server = server.restart().await;
    assert_eq!(labels(&server, id).await, json!(["dns"]));
}

#[tokio::test]
async fn chosen_labels_win() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = with_agent(&server, &admin, &fake).await;
    choose(&admin, id, json!({ "dns": false, "dhcp": true })).await;
    report(&server, &key, WITH_DNS).await;
    assert_eq!(labels(&server, id).await, json!(["dhcp"]));
    choose(&admin, id, json!({})).await;
    assert_eq!(labels(&server, id).await, json!(["dns"]));
    report(&server, &key, REPORT).await;
    assert_eq!(labels(&server, id).await, json!([]));
    report(&server, &key, WITH_DNS).await;
    let agent = format!("/api/nodes/{id}/guests/102/agent");
    assert_eq!(admin.send(Method::DELETE, &agent, Value::Null).await.0, 204);
    assert_eq!(labels(&server, id).await, json!([]));
}

#[tokio::test]
async fn old_labels_stay_chosen() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, _) = with_agent(&server, &admin, &fake).await;
    choose(&admin, id, json!({ "dns": true })).await;
    fake.stop();
    // As version 0.6 wrote them.
    let connection = rusqlite::Connection::open(server.dir.path().join("rookery.db")).unwrap();
    let old = connection.execute(
        "UPDATE guests SET labels = '[\"dns\"]' WHERE vmid = 102",
        [],
    );
    assert_eq!(old.unwrap(), 1);
    drop(connection);
    let server = server.restart().await;
    assert_eq!(labels(&server, id).await, json!(["dns"]));
    assert_eq!(view(&server, id).await["chosen"], json!({ "dns": true }));
}
