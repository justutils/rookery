//! API tokens: creating them, what they may do and how they end.

mod support;

use std::time::Duration;

use reqwest::Method;
use rookery::gateway::{Privilege, Target, Token};
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, PASSWORD, TestServer, node_input};

const LXC: &str = "/nodes/node-a/lxc";

fn everything(privileges: &[&str]) -> Value {
    json!([{ "privileges": privileges }])
}

fn input(name: &str, grants: Value) -> Value {
    json!({ "name": name, "expires_at": null, "grants": grants, "password": PASSWORD })
}

async fn create(admin: &Admin<'_>, body: Value) -> (u16, Value) {
    admin.send(Method::POST, "/api/tokens", body).await
}

async fn created(admin: &Admin<'_>, name: &str, grants: Value) -> (i64, String) {
    let (status, body) = create(admin, input(name, grants)).await;
    assert_eq!(status, 201, "{body}");
    let secret = body["secret"].as_str().unwrap();
    let header = format!("PVEAPIToken=rookery@pve!{name}={secret}");
    (body["token"]["id"].as_i64().unwrap(), header)
}

async fn check(server: &TestServer, header: &str) -> Option<Token> {
    use rookery::clock::Clock;
    server.state.tokens.check(header, server.clock.now()).await
}

fn may(server: &TestServer, token: &Token, privilege: &str, target: Target) -> bool {
    let privilege = Privilege::from_name(privilege).unwrap();
    token.may(privilege, target, &server.state.guests)
}

async fn add(server: &TestServer, admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    wait(|| server.state.guests.get(id, 102).is_ok()).await;
    id
}

async fn wait(done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it did not happen");
}

fn container(name: &str) -> Value {
    json!([{ "vmid": 102, "name": name, "status": "running", "uptime": 5 }])
}

fn config(name: &str, mac: &str) -> Value {
    json!({ "hostname": name, "digest": "d", "net0": format!("name=eth0,hwaddr={mac},ip=dhcp") })
}

#[tokio::test]
async fn secret_is_shown_once() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (status, body) = create(&admin, input("backup-1", everything(&["VM.Audit"]))).await;
    assert_eq!(status, 201, "{body}");
    let secret = body["secret"].as_str().unwrap().to_owned();
    let groups: Vec<_> = secret.split('-').map(str::len).collect();
    assert_eq!(groups, [8, 4, 4, 4, 12]);
    assert_eq!(&secret[14..15], "4");
    assert!(secret.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));

    let (_, list) = admin.get("/api/tokens").await;
    assert_eq!(list["tokens"][0]["name"], "backup-1");
    assert_eq!(list["tokens"][0]["last_used"], Value::Null);
    assert_eq!(list["privileges"].as_array().unwrap().len(), 47);
    assert!(!list.to_string().contains(&secret));
    for file in std::fs::read_dir(server.dir.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        let found = bytes.windows(secret.len()).any(|w| w == secret.as_bytes());
        assert!(!found);
    }
}

#[tokio::test]
async fn header_is_checked() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (_, header) = created(&admin, "one", everything(&["VM.Audit"])).await;
    assert_eq!(check(&server, &header).await.unwrap().name, "one");
    let spaced = header.replacen('=', " ", 1);
    assert!(check(&server, &spaced).await.is_some());
    let escaped = header.replace('!', "%21");
    assert!(check(&server, &escaped).await.is_some());
    let secret = header.rsplit('=').next().unwrap();
    for wrong in [
        String::new(),
        "PVEAPIToken=".into(),
        format!("PVEAPIToken=rookery@pve!one={}", "0".repeat(36)),
        format!("PVEAPIToken=rookery@pve!two={secret}"),
        format!("PVEAPIToken=root@pam!one={secret}"),
        format!("Bearer {secret}"),
        format!("{header}0"),
    ] {
        assert!(check(&server, &wrong).await.is_none(), "{wrong}");
    }
    let (_, list) = admin.get("/api/tokens").await;
    assert_eq!(list["tokens"][0]["last_used"], 1_800_000_000);
    // It is there after a restart too.
    let cookie = admin.cookie.clone();
    let server = server.restart().await;
    assert!(check(&server, &header).await.is_some());
    let admin = server.with_cookie(cookie).await;
    let (_, list) = admin.get("/api/tokens").await;
    assert_eq!(list["tokens"][0]["last_used"], 1_800_000_000);
}

#[tokio::test]
async fn creation_needs_the_password() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut body = input("one", everything(&["VM.Audit"]));
    body["password"] = json!("wrong");
    for _ in 0..5 {
        let (status, answer) = create(&admin, body.clone()).await;
        assert_eq!(
            (status, &answer["error"]["code"]),
            (403, &json!("wrong_password"))
        );
    }
    assert_eq!(create(&admin, body).await.0, 429);
    assert_eq!(admin.get("/api/tokens").await.1["tokens"], json!([]));
}

#[tokio::test]
async fn bad_requests_are_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    created(&admin, "taken", everything(&["VM.Audit"])).await;
    let good = everything(&["VM.Audit"]);
    let guest = |vmid: u32, privilege: &str| json!([{ "node_id": id, "vmid": vmid, "privileges": [privilege] }]);
    for (name, grants, status, code) in [
        ("1a", good.clone(), 422, "invalid_name"),
        ("a", good.clone(), 422, "invalid_name"),
        ("a b", good.clone(), 422, "invalid_name"),
        ("", good.clone(), 422, "invalid_name"),
        ("taken", good.clone(), 409, "token_name_taken"),
        ("ok", json!([]), 422, "no_permission"),
        ("ok", everything(&[]), 422, "no_permission"),
        ("ok", everything(&["VM.Allocate"]), 422, "closed_privilege"),
        ("ok", everything(&["VM.Nothing"]), 422, "closed_privilege"),
        ("ok", guest(999, "VM.Audit"), 404, "guest_not_found"),
        ("ok", guest(102, "Sys.Audit"), 422, "not_for_a_guest"),
        (
            "ok",
            json!([{ "node_id": 99, "privileges": ["VM.Audit"] }]),
            404,
            "not_found",
        ),
        (
            "ok",
            json!([{ "vmid": 102, "privileges": ["VM.Audit"] }]),
            422,
            "invalid_request",
        ),
    ] {
        let (found, body) = create(&admin, input(name, grants)).await;
        assert_eq!(
            (found, &body["error"]["code"]),
            (status, &json!(code)),
            "{name}"
        );
    }
    let mut old = input("ok", good);
    old["expires_at"] = json!(1_800_000_000);
    let (status, body) = create(&admin, old).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (422, &json!("invalid_expiry"))
    );
}

#[tokio::test]
async fn tokens_end() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut body = input("short", everything(&["VM.Audit"]));
    body["expires_at"] = json!(1_800_000_060);
    let (_, answer) = create(&admin, body).await;
    let secret = answer["secret"].as_str().unwrap();
    let header = format!("PVEAPIToken=rookery@pve!short={secret}");
    server.clock.advance(59);
    assert!(check(&server, &header).await.is_some());
    server.clock.advance(1);
    assert!(check(&server, &header).await.is_none());

    let (id, header) = created(&admin, "other", everything(&["VM.Audit"])).await;
    let path = format!("/api/tokens/{id}");
    let (status, _) = admin.send(Method::DELETE, &path, Value::Null).await;
    assert_eq!(status, 204);
    assert!(check(&server, &header).await.is_none());
    assert_eq!(admin.send(Method::DELETE, &path, Value::Null).await.0, 404);
}

#[tokio::test]
async fn permissions_can_change() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (id, header) = created(&admin, "one", everything(&["VM.Audit"])).await;
    let path = format!("/api/tokens/{id}");
    let mut body = input("ignored", everything(&["VM.PowerMgmt"]));
    body["password"] = json!("wrong");
    assert_eq!(admin.send(Method::PUT, &path, body.clone()).await.0, 403);
    body["password"] = json!(PASSWORD);
    let (status, answer) = admin.send(Method::PUT, &path, body).await;
    assert_eq!((status, &answer["token"]["name"]), (200, &json!("one")));
    let token = check(&server, &header).await.unwrap();
    assert!(may(&server, &token, "VM.PowerMgmt", Target::Everything));
    assert!(!may(&server, &token, "VM.Audit", Target::Everything));
}

#[tokio::test]
async fn places_hold_what_they_say() {
    let (server, a, b) = (
        TestServer::start().await,
        FakePve::start().await,
        FakePve::start().await,
    );
    let admin = server.set_up().await;
    let first = add(&server, &admin, &a).await;
    let mut other = node_input(&b);
    other["name"] = json!("Node B");
    let (_, body) = admin.send(Method::POST, "/api/nodes", other).await;
    let second = body["node"]["id"].as_i64().unwrap();
    let grants = json!([
        { "node_id": first, "privileges": ["Sys.Audit", "VM.Audit"] },
        { "node_id": first, "vmid": 102, "privileges": ["VM.PowerMgmt"] },
    ]);
    let (_, header) = created(&admin, "one", grants).await;
    let token = check(&server, &header).await.unwrap();
    for (privilege, target, expected) in [
        ("Sys.Audit", Target::Node(first), true),
        ("VM.Audit", Target::Guest(first, 102), true),
        ("VM.PowerMgmt", Target::Guest(first, 102), true),
        ("VM.PowerMgmt", Target::Guest(first, 101), false),
        ("VM.PowerMgmt", Target::Node(first), false),
        ("Sys.Audit", Target::Node(second), false),
        ("VM.Audit", Target::Guest(second, 102), false),
        ("Sys.Audit", Target::Everything, false),
    ] {
        let found = may(&server, &token, privilege, target);
        assert_eq!(found, expected, "{privilege} {target:?}");
    }
    // Without the node, its permissions are gone.
    let path = format!("/api/nodes/{first}");
    admin.send(Method::DELETE, &path, Value::Null).await;
    let token = check(&server, &header).await.unwrap();
    assert!(token.grants.is_empty());
}

#[tokio::test]
async fn permission_does_not_pass_to_another_guest() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mac = "02:00:00:00:00:77";
    let path = format!("{LXC}/102/config");
    fake.respond("GET", LXC, 200, container("web"));
    fake.respond("GET", &path, 200, config("web", mac));
    let id = add(&server, &admin, &fake).await;
    wait(|| {
        let guest = server.state.guests.get(id, 102).unwrap();
        guest
            .networks
            .iter()
            .any(|one| one.mac.as_deref() == Some(mac))
    })
    .await;
    let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.PowerMgmt"] }]);
    let (_, header) = created(&admin, "one", grants).await;
    let token = check(&server, &header).await.unwrap();
    let allowed = || may(&server, &token, "VM.PowerMgmt", Target::Guest(id, 102));
    let named = |name: &str| {
        let guest = server.state.guests.get(id, 102);
        guest.is_ok_and(|guest| guest.status.name == name)
    };
    assert!(allowed());

    // The same one with another name.
    fake.respond("GET", &path, 200, config("www", mac));
    fake.respond("GET", LXC, 200, container("www"));
    wait(|| named("www") && allowed()).await;

    // Another one with its ID.
    fake.respond("GET", &path, 200, config("mail", "02:00:00:00:00:88"));
    // Its page reads the configuration before the list shows that it is another one.
    let page = format!("/api/nodes/{id}/guests/102");
    assert_eq!(admin.get(&page).await.0, 200);
    fake.respond("GET", LXC, 200, container("mail"));
    wait(|| named("mail")).await;
    assert!(!allowed());
    let (_, list) = admin.get("/api/tokens").await;
    assert_eq!(list["tokens"][0]["grants"][0]["ended"], true);
}

#[tokio::test]
async fn permission_ends_with_its_guest() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    fake.respond("GET", LXC, 200, container("web"));
    let id = add(&server, &admin, &fake).await;
    let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.PowerMgmt"] }]);
    let (_, header) = created(&admin, "one", grants).await;
    let token = check(&server, &header).await.unwrap();
    let allowed = || may(&server, &token, "VM.PowerMgmt", Target::Guest(id, 102));
    assert!(allowed());
    fake.respond("GET", LXC, 200, json!([]));
    wait(|| server.state.guests.get(id, 102).is_err()).await;
    assert!(!allowed());
    // Deleted and made again with the same name.
    fake.respond("GET", LXC, 200, container("web"));
    wait(|| server.state.guests.get(id, 102).is_ok()).await;
    assert!(!allowed());
}

#[tokio::test]
async fn permission_for_a_guest_survives_a_restart() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.PowerMgmt"] }]);
    let (_, header) = created(&admin, "one", grants).await;
    let server = server.restart().await;
    wait(|| server.state.guests.get(id, 102).is_ok()).await;
    let token = check(&server, &header).await.unwrap();
    assert!(may(&server, &token, "VM.PowerMgmt", Target::Guest(id, 102)));
}

/// A script can delete a guest and make it again between two lists.
#[tokio::test]
async fn permission_ends_when_only_the_cards_or_the_birth_differ() {
    let old = "02:00:00:00:00:77";
    let new = "02:00:00:00:00:88";
    let born = |mac: &str, time: Option<u32>| {
        let mut config = config("web", mac);
        if let Some(time) = time {
            config["meta"] = json!(format!("creation-pve=9.1,ctime={time}"));
        }
        config
    };
    for (before, after, ends) in [
        (born(old, None), born(new, None), true),
        (born(old, Some(1)), born(old, Some(2)), true),
        // A new card in the same guest.
        (born(old, Some(1)), born(new, Some(1)), false),
    ] {
        let (server, fake) = (TestServer::start().await, FakePve::start().await);
        let admin = server.set_up().await;
        let path = format!("{LXC}/102/config");
        fake.respond("GET", LXC, 200, container("web"));
        fake.respond("GET", &path, 200, before.clone());
        let id = add(&server, &admin, &fake).await;
        let page = format!("/api/nodes/{id}/guests/102");
        assert_eq!(admin.get(&page).await.0, 200);
        let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.PowerMgmt"] }]);
        let (_, header) = created(&admin, "one", grants).await;
        let token = check(&server, &header).await.unwrap();
        let allowed = || may(&server, &token, "VM.PowerMgmt", Target::Guest(id, 102));
        assert!(allowed());
        let choice = json!({ "mode": "always", "chosen": {} });
        let (status, _) = admin.send(Method::PUT, &page, choice).await;
        assert_eq!(status, 200);
        fake.respond("GET", &path, 200, after.clone());
        // Opening the page reads the configuration.
        let (_, guest) = admin.get(&page).await;
        assert_eq!(allowed(), !ends, "{before} {after}");
        // What the administrator chose for this name is not lost.
        assert_eq!(guest["mode"], "always");
    }
}

#[tokio::test]
async fn saving_a_token_does_not_give_an_old_permission_to_a_new_guest() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    fake.respond("GET", LXC, 200, container("web"));
    let id = add(&server, &admin, &fake).await;
    let grants = |kept: bool| json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.Audit"], "kept": kept }]);
    let (token, _) = created(&admin, "one", grants(false)).await;
    let path = format!("/api/tokens/{}", token);
    let save = |kept| admin.send(Method::PUT, &path, input("one", grants(kept)));
    assert_eq!(save(true).await.0, 200);
    fake.respond("GET", LXC, 200, json!([]));
    wait(|| server.state.guests.get(id, 102).is_err()).await;
    fake.respond("GET", LXC, 200, container("web"));
    wait(|| server.state.guests.get(id, 102).is_ok()).await;
    // The page was open since before.
    let (status, body) = save(true).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (404, &json!("guest_not_found"))
    );
    assert_eq!(save(false).await.0, 200);
}

#[tokio::test]
async fn tokens_are_by_name_also_after_a_failed_revoke() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut ids = Vec::new();
    for name in ["beta", "Alpha", "gamma"] {
        ids.push(created(&admin, name, everything(&["VM.Audit"])).await.0);
    }
    let names = || -> Vec<_> {
        let tokens = server.state.tokens.list().into_iter();
        tokens.map(|one| one.name).collect()
    };
    assert_eq!(names(), ["Alpha", "beta", "gamma"]);
    let broken = "CREATE TRIGGER stop BEFORE DELETE ON api_tokens
                  BEGIN SELECT RAISE(ABORT, 'no'); END";
    let work = move |connection: &mut rusqlite::Connection| Ok(connection.execute_batch(broken)?);
    server.state.db.call(work).await.unwrap();
    let path = format!("/api/tokens/{}", ids[0]);
    let (status, _) = admin.send(Method::DELETE, &path, Value::Null).await;
    assert_eq!(status, 500);
    assert_eq!(names(), ["Alpha", "beta", "gamma"]);
}
