mod support;

use reqwest::Method;
use rusqlite::Connection;
use serde_json::{Value, json};
use support::TestServer;
use support::agent::{CARD, add, ask, code_of, invite, join, joined, path};
use support::fake_pve::FakePve;

const CONFIG: &str = "/nodes/node-a/lxc/102/config";

#[tokio::test]
async fn guest_joins_once() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let (_, body) = admin.send(Method::POST, &path(id), Value::Null).await;
    assert_eq!(body["port"], server.address.port());
    assert_eq!(body["address"], Value::Null);
    let certificate = server.certificate().await;
    let (_, certificate) = x509_parser::parse_x509_certificate(&certificate).unwrap();
    let digest = <sha2::Sha256 as sha2::Digest>::digest(certificate.public_key().raw);
    let pin = pem::encode(&pem::Pem::new("X", digest.to_vec()));
    let pin = pin.lines().nth(1).unwrap().trim();
    assert_eq!(body["pin"], pin);

    let code = body["code"].as_str().unwrap();
    let key = joined(&server, code).await;
    assert_eq!(
        ask(&server, &key, CARD).await.text().await.unwrap(),
        "nothing\n"
    );
    let refused = (403, "agent_code".to_owned());
    assert_eq!(code_of(join(&server, code, CARD).await).await, refused);

    let late = invite(&admin, id).await;
    server.clock.advance(15 * 60 + 1);
    assert_eq!(code_of(join(&server, &late, CARD).await).await, refused);
    // A new code takes the place of the last one.
    let (old, new) = (invite(&admin, id).await, invite(&admin, id).await);
    assert_eq!(code_of(join(&server, &old, CARD).await).await, refused);
    let second = joined(&server, &new).await;
    assert_eq!(ask(&server, &key, CARD).await.status(), 401);
    assert_eq!(ask(&server, &second, CARD).await.status(), 200);

    let mut last = 0;
    for _ in 0..8 {
        last = join(&server, "wrong", CARD).await.status().as_u16();
    }
    assert_eq!(last, 429);
}

/// Whoever has a code must not use it to guess the password without waiting.
#[tokio::test]
async fn code_in_the_wrong_place_counts() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let code = invite(&admin, id).await;
    let mut last = 0;
    for _ in 0..8 {
        let answer = join(&server, &code, "02:00:00:00:99:99").await;
        last = answer.status().as_u16();
    }
    assert_eq!(last, 429);
}

#[tokio::test]
async fn copy_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let code = invite(&admin, id).await;
    let other = (403, "agent_other_machine".to_owned());
    // Pasted in the console of another guest: the code still works in the right one.
    let wrong = join(&server, &code, "02:00:00:00:99:99").await;
    assert_eq!(code_of(wrong).await, other);
    assert_eq!(code_of(join(&server, &code, "").await).await, other);
    let key = joined(&server, &code).await;
    let copy = ask(&server, &key, "02:00:00:00:99:99").await;
    assert_eq!(code_of(copy).await, other);
    let both = format!("02:00:00:00:99:99 {}", CARD.to_uppercase());
    assert_eq!(ask(&server, &key, &both).await.status(), 200);

    // The card was changed in Proxmox after Rookery read it. The date of birth is the same.
    let moved = "02:00:00:00:77:77";
    let config = |card: &str, born: &str| {
        let net = format!("name=eth0,bridge=vmbr0,hwaddr={card},ip=dhcp");
        json!({ "digest": "x", "hostname": "guest-102", "net0": net, "meta": born })
    };
    fake.respond("GET", CONFIG, 200, config(CARD, "ctime=5"));
    admin.get(&format!("/api/nodes/{id}/guests/102")).await;
    fake.respond("GET", CONFIG, 200, config(moved, "ctime=5"));
    assert_eq!(ask(&server, &key, moved).await.status(), 403);
    server.clock.advance(61);
    assert_eq!(ask(&server, &key, moved).await.status(), 200);
    // With another one it is another guest, and the key ends within the same call.
    fake.respond("GET", CONFIG, 200, config(CARD, "ctime=6"));
    server.clock.advance(61);
    assert_eq!(ask(&server, &key, CARD).await.status(), 401);
}

#[tokio::test]
async fn key_ends_with_its_guest() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let cookie = admin.cookie.clone();
    let id = add(&admin, &fake).await;
    let key = joined(&server, &invite(&admin, id).await).await;
    // Another command also saves what was just read of the guest.
    invite(&admin, id).await;
    // The node is off and Rookery starts again: the key stays.
    fake.stop();
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    assert_eq!(ask(&server, &key, CARD).await.status(), 200);

    assert_eq!(
        admin.send(Method::DELETE, &path(id), Value::Null).await.0,
        204
    );
    assert_eq!(ask(&server, &key, CARD).await.status(), 401);
}

#[tokio::test]
async fn key_ends_when_another_guest_takes_the_place() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let key = joined(&server, &invite(&admin, id).await).await;
    let code = invite(&admin, id).await;
    let before = server.state.guests.identity(id, 102);
    fake.respond("GET", "/nodes/node-a/lxc", 200, json!([]));
    for _ in 0..500 {
        if server.state.guests.identity(id, 102) != before {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(ask(&server, &key, CARD).await.status(), 503);
    let again = json!([{ "vmid": 102, "name": "dns", "status": "running", "uptime": 5 }]);
    fake.respond("GET", "/nodes/node-a/lxc", 200, again);
    for _ in 0..500 {
        if server.state.guests.identity(id, 102).is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(ask(&server, &key, CARD).await.status(), 401);
    assert_eq!(join(&server, &code, CARD).await.status(), 403);

    let key = joined(&server, &invite(&admin, id).await).await;
    let node = format!("/api/nodes/{id}");
    assert_eq!(admin.send(Method::DELETE, &node, Value::Null).await.0, 204);
    assert_eq!(ask(&server, &key, CARD).await.status(), 401);
}

#[tokio::test]
async fn agent_sees_nothing_else() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let key = joined(&server, &invite(&admin, id).await).await;
    for path in ["/api/nodes", "/api/events", "/api2/json/nodes", &path(id)] {
        let without = server.get(path).await;
        let with = server.http.get(server.url(path)).bearer_auth(&key);
        let with = with.header("x-rookery-cards", CARD).send().await.unwrap();
        assert_eq!(with.status(), without.status(), "{path}");
        assert_ne!(with.status(), 200, "{path}");
    }
    let request = server.http.post(server.url("/agent/v1/ask"));
    let request = request.header("cookie", &admin.cookie);
    let request = request.header("x-rookery-cards", CARD);
    assert_eq!(request.send().await.unwrap().status(), 401);
    assert_eq!(server.post(&path(id), Value::Null).await.status(), 401);
}

#[tokio::test]
async fn key_is_nowhere() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let code = invite(&admin, id).await;
    let key = joined(&server, &code).await;
    let connection = Connection::open(server.dir.path().join("rookery.db")).unwrap();
    connection
        .pragma_update(None, "wal_checkpoint", "TRUNCATE")
        .unwrap();
    let bytes = std::fs::read(server.dir.path().join("rookery.db")).unwrap();
    for secret in [&key, &code] {
        let found = bytes
            .windows(secret.len())
            .any(|part| part == secret.as_bytes());
        assert!(!found);
    }
    let shown = format!("{:?}", server.state.guests.snapshot());
    assert!(!shown.contains(&key));
}
