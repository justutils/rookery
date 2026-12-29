//! What only `root@pam` can do on a node, and what is left of its password.

mod support;

use std::io::Write;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::{CSRF, FakePve, Recorded, TICKET};
use support::{Admin, TestServer, node_input};

const NODE: &str = "/nodes/node-a";
const PASSWORD: &str = "root-password-é&=+";
const CODE: &str = "314159";
const NEW_PASSWORD: &str = "container-password";
const TOTP: (&str, &str) = (r#"{"totp":true,"recovery":"low"}"#, CODE);

/// Everything that the tests of this file write to the log, from the most talkative level.
static LOG: LazyLock<Mutex<Vec<u8>>> = LazyLock::new(|| {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        // The six digits of the microseconds sometimes are the same as a code.
        .without_time()
        .with_writer(|| Log)
        .init();
    Mutex::default()
});

struct Log;

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOG.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

async fn add(server: &TestServer, admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let task = json!("UPID:node-a:0000000A:00000001:6B49D200:vzcreate:105:root@pam:");
    let done = json!({ "status": "stopped", "exitstatus": "OK" });
    let path = format!("{NODE}/tasks/{}/status", task.as_str().unwrap());
    fake.respond("GET", &path, 200, done);
    fake.respond("POST", &format!("{NODE}/lxc"), 200, task);
    fake.respond("PUT", &format!("{NODE}/lxc/102/config"), 200, Value::Null);
    let input = node_input(fake);
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    for _ in 0..500 {
        if server.state.guests.get(id, 102).is_ok() {
            fake.forget_requests();
            return id;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the guests did not come");
}

fn container(changes: Value) -> Value {
    let mut new = json!({
        "type": "container", "vmid": 105, "name": "web", "password": NEW_PASSWORD,
        "template": "local:vztmpl/debian-13-standard_13.1-2_amd64.tar.zst",
        "storage": "local-lvm", "disk_gib": 8, "memory": 512, "nesting": true,
        "net": { "bridge": "vmbr0" },
    });
    let new = new.as_object_mut().unwrap();
    new.extend(changes.as_object().unwrap().clone());
    json!(new)
}

fn proof(password: &str, code: Option<&str>) -> Value {
    json!({ "password": password, "code": code })
}

async fn create(admin: &Admin<'_>, id: i64, changes: Value) -> (u16, Value) {
    let path = format!("/api/nodes/{id}/guests");
    let (status, body) = admin.send(Method::POST, &path, container(changes)).await;
    if status == 202 {
        return (status, body);
    }
    (status, body["error"]["code"].clone())
}

async fn privileged(admin: &Admin<'_>, id: i64, proof: Value) -> (u16, Value) {
    create(admin, id, json!({ "privileged": true, "proof": proof })).await
}

/// The requests to one address, and the ones with the ticket.
fn sent(fake: &FakePve, path: &str) -> Vec<Recorded> {
    let requests = fake.requests().into_iter();
    requests
        .filter(|one| one.method != "GET" && one.path == path)
        .collect()
}

fn with_ticket(fake: &FakePve) -> Vec<Recorded> {
    let requests = fake.requests().into_iter();
    requests
        .filter(|one| !one.cookie.is_empty() || !one.csrf.is_empty())
        .collect()
}

async fn ended(server: &TestServer) -> Value {
    for _ in 0..500 {
        let jobs = json!(server.state.jobs.snapshot());
        let last = jobs.as_array().unwrap().last().cloned().unwrap();
        if last["ended"].is_number() {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it did not end");
}

#[tokio::test]
async fn privileged_uses_the_ticket_once() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, None);
    let refused = (403, json!("root_password_needed"));
    assert_eq!(privileged(&admin, id, Value::Null).await, refused);
    assert!(sent(&fake, "/access/ticket").is_empty());
    let (status, _) = privileged(&admin, id, proof(PASSWORD, None)).await;
    assert_eq!(status, 202);
    assert_eq!(ended(&server).await["outcome"], "ok");
    let logins = sent(&fake, "/access/ticket");
    assert_eq!(logins.len(), 1);
    // Nobody has to say who is asking for a ticket.
    assert_eq!(
        (logins[0].authorization.as_str(), logins[0].cookie.as_str()),
        ("", "")
    );
    let used = with_ticket(&fake);
    assert_eq!(used.len(), 1);
    assert_eq!(
        (used[0].method.as_str(), used[0].path.as_str()),
        ("POST", "/nodes/node-a/lxc")
    );
    assert_eq!(used[0].cookie, format!("PVEAuthCookie={TICKET}"));
    assert_eq!(
        (used[0].csrf.as_str(), used[0].authorization.as_str()),
        (CSRF, "")
    );
    assert!(used[0].body.contains("unprivileged=0"));
}

#[tokio::test]
async fn second_factor() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, Some(TOTP));
    for empty in [None, Some(""), Some(" ")] {
        let needed = (403, json!("root_code_needed"));
        assert_eq!(privileged(&admin, id, proof(PASSWORD, empty)).await, needed);
    }
    let wrong = (403, json!("root_code_wrong"));
    assert_eq!(
        privileged(&admin, id, proof(PASSWORD, Some("000000"))).await,
        wrong
    );
    assert!(with_ticket(&fake).is_empty());
    let (status, _) = privileged(&admin, id, proof(PASSWORD, Some(" 314159 "))).await;
    assert_eq!(status, 202);
    ended(&server).await;
    let logins = sent(&fake, "/access/ticket");
    let last = &logins[logins.len() - 1].body;
    assert!(last.contains("password=totp%3A314159"), "{last}");
    assert!(last.contains("tfa-challenge=PVE%3A%21tfa%21"), "{last}");
    assert_eq!(
        with_ticket(&fake)[0].cookie,
        format!("PVEAuthCookie={TICKET}")
    );
}

#[tokio::test]
async fn only_hardware_keys_is_said() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, Some((r#"{"webauthn":{"publicKey":{}}}"#, "")));
    // The password is right, so trying again is not an attack.
    for _ in 0..5 {
        let other = (409, json!("root_other_factor"));
        assert_eq!(privileged(&admin, id, proof(PASSWORD, None)).await, other);
    }
}

#[tokio::test]
async fn wrong_password_then_wait() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, Some(TOTP));
    let try_with = async |password, code| privileged(&admin, id, proof(password, code)).await;
    let (wrong, wait) = (json!("root_password_wrong"), json!("too_many_attempts"));
    assert_eq!(try_with("no", None).await, (403, wrong.clone()));
    assert_eq!(try_with(PASSWORD, Some("1")).await.1, "root_code_wrong");
    // A right password without its code does not clear the wrong codes.
    assert_eq!(try_with(PASSWORD, None).await.1, "root_code_needed");
    assert_eq!(try_with("no", None).await, (403, wrong.clone()));
    fake.forget_requests();
    assert_eq!(try_with(PASSWORD, Some(CODE)).await, (429, wait.clone()));
    assert!(sent(&fake, "/access/ticket").is_empty());
    server.clock.advance(30);
    assert_eq!(try_with("no", None).await.1, wrong);
    server.clock.advance(59);
    assert_eq!(try_with(PASSWORD, Some(CODE)).await.1, wait);
    server.clock.advance(1);
    assert_eq!(try_with(PASSWORD, Some(CODE)).await.0, 202);
    ended(&server).await;
    // It starts again from zero.
    assert_eq!(try_with("no", None).await.1, wrong);
    assert_eq!(try_with("no", None).await.1, wrong);
}

/// Proxmox blocks the codes after 8 wrong ones in a row, whatever the time between them.
#[tokio::test]
async fn wrong_codes_stop_before_proxmox_blocks_them() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, Some(TOTP));
    let code = async |code| privileged(&admin, id, proof(PASSWORD, Some(code))).await;
    for _ in 0..5 {
        assert_eq!(code("1").await, (403, json!("root_code_wrong")));
        server.clock.advance(900);
    }
    fake.forget_requests();
    let stopped = (409, json!("root_codes_stopped"));
    for _ in 0..3 {
        server.clock.advance(86_400);
        assert_eq!(code(CODE).await, stopped);
    }
    assert!(sent(&fake, "/access/ticket").is_empty());
    // A login on the page of Proxmox starts its count again.
    let again = |code| json!({ "password": PASSWORD, "code": code, "codes_work": true });
    let wrong = privileged(&admin, id, again("1")).await;
    assert_eq!(wrong, (403, json!("root_code_wrong")));
    server.clock.advance(900);
    assert_eq!(code(CODE).await.0, 202);
}

#[tokio::test]
async fn attempts_are_per_node() {
    let server = TestServer::start().await;
    let (fake, other) = (FakePve::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let mut input = node_input(&other);
    input["name"] = json!("other");
    let (_, body) = admin.send(Method::POST, "/api/nodes", input).await;
    let second = body["node"]["id"].as_i64().unwrap();
    other.respond("POST", &format!("{NODE}/lxc"), 200, json!("UPID:x"));
    fake.set_root(PASSWORD, None);
    other.set_root("another", None);
    while server.state.guests.get(second, 102).is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // All at once: they do not get past the limit.
    let tries = (0..6).map(|_| privileged(&admin, id, proof("no", None)));
    let answers = futures_util::future::join_all(tries).await;
    let blocked = answers.iter().filter(|(status, _)| *status == 429).count();
    assert_eq!((blocked, sent(&fake, "/access/ticket").len()), (3, 3));
    assert_eq!(
        privileged(&admin, second, proof("another", None)).await.0,
        202
    );
}

#[tokio::test]
async fn nothing_secret_is_kept() {
    LazyLock::force(&LOG);
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, Some(TOTP));
    let mut answers = String::new();
    for (password, code) in [
        ("wrong-root-password", None),
        (PASSWORD, None),
        (PASSWORD, Some("271828")),
        (PASSWORD, Some(CODE)),
    ] {
        let (_, body) = privileged(&admin, id, proof(password, code)).await;
        answers.push_str(&body.to_string());
    }
    answers.push_str(&ended(&server).await.to_string());
    // Proxmox refuses the creation itself.
    fake.respond("POST", &format!("{NODE}/lxc"), 500, json!("no space"));
    let (_, body) = privileged(&admin, id, proof(PASSWORD, Some(CODE))).await;
    answers.push_str(&body.to_string());
    let last = ended(&server).await;
    assert!(last["message"].as_str().unwrap().contains("no space"));
    answers.push_str(&last.to_string());
    // Something that is not a proof at all.
    let odd = json!({ "privileged": true, "proof": { "password": [PASSWORD] } });
    answers.push_str(&create(&admin, id, odd).await.1.to_string());

    let mut places = vec![("the answers", answers.into_bytes())];
    places.push(("the log", LOG.lock().unwrap().clone()));
    for file in std::fs::read_dir(server.dir.path()).unwrap() {
        places.push(("the data", std::fs::read(file.unwrap().path()).unwrap()));
    }
    assert!(places[1].1.len() > 1000, "the log is not empty");
    let secrets = [
        "wrong-root-password",
        "root-password",
        CODE,
        "271828",
        NEW_PASSWORD,
        "cm9vdC10aWNrZXQ",
        "aGFsZi10aWNrZXQ",
        "Y3NyZi10b2tlbg",
    ];
    for (place, bytes) in places {
        for secret in secrets {
            let mut parts = bytes.windows(secret.len());
            if let Some(at) = parts.position(|part| part == secret.as_bytes()) {
                let around = &bytes[at.saturating_sub(200)..bytes.len().min(at + 200)];
                let around = String::from_utf8_lossy(around);
                panic!("{secret} is in {place}: {around}");
            }
        }
    }
}

#[tokio::test]
async fn devices_go_in_the_creation() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, None);
    let changes = json!({
        "devices": ["/dev/ttyUSB0"], "features": ["keyctl"], "proof": proof(PASSWORD, None),
    });
    assert_eq!(create(&admin, id, changes).await.0, 202);
    ended(&server).await;
    let created = sent(&fake, "/nodes/node-a/lxc");
    assert_eq!(created.len(), 1);
    let body = &created[0].body;
    assert!(body.contains("dev0=%2Fdev%2FttyUSB0"), "{body}");
    assert!(body.contains("features=nesting%3D1%2Ckeyctl%3D1"), "{body}");
    assert!(body.contains("unprivileged=1"), "{body}");
    assert!(sent(&fake, "/nodes/node-a/lxc/105/config").is_empty());
}

#[tokio::test]
async fn token_is_used_without_a_need() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, None);
    // Even if someone sends a password that nobody needs.
    let changes = json!({ "proof": proof(PASSWORD, None) });
    assert_eq!(create(&admin, id, changes).await.0, 202);
    ended(&server).await;
    assert!(sent(&fake, "/access/ticket").is_empty());
    assert!(with_ticket(&fake).is_empty());
}

#[tokio::test]
async fn changed_certificate_gets_no_password() {
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, None);
    let client = server.state.nodes.client(id).await.unwrap();
    fake.stop();
    fake.change_certificate();
    fake.resume().await;
    fake.forget_requests();
    let error = client.log_in("root@pam", PASSWORD, None).await.unwrap_err();
    assert!(matches!(
        error,
        rookery::pve::PveError::FingerprintMismatch { .. }
    ));
    let (status, _) = privileged(&admin, id, proof(PASSWORD, None)).await;
    assert_ne!(status, 202);
    assert!(sent(&fake, "/access/ticket").is_empty());
}

#[tokio::test]
async fn devices_of_a_container_change() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let config = json!({
        "digest": "one", "unprivileged": 1, "features": "nesting=1",
        "dev0": "/dev/net/tun,mode=0666", "hostname": "guest-102",
    });
    fake.respond("GET", &format!("{NODE}/lxc/102/config"), 200, config);
    fake.respond("GET", &format!("{NODE}/lxc/102/pending"), 200, json!([]));
    let id = add(&server, &admin, &fake).await;
    fake.set_root(PASSWORD, None);
    let path = format!("/api/nodes/{id}/guests/102/devices");
    let change = async |digest: &str, devices: Value, proof: Value| {
        let body =
            json!({ "devices": devices, "features": ["fuse"], "digest": digest, "proof": proof });
        let (status, body) = admin.send(Method::PUT, &path, body).await;
        (status, body["error"]["code"].clone())
    };
    let both = json!(["/dev/net/tun", "/dev/ttyUSB0"]);
    assert_eq!(
        change("two", both.clone(), Value::Null).await.1,
        "config_changed"
    );
    assert_eq!(
        change("one", json!(["/etc/x"]), Value::Null).await.1,
        "create_device"
    );
    assert_eq!(
        change("one", both.clone(), Value::Null).await.1,
        "root_password_needed"
    );
    assert_eq!(change("one", both, proof(PASSWORD, None)).await.0, 200);
    let used = with_ticket(&fake);
    assert_eq!(used.len(), 1);
    let body = "dev1=%2Fdev%2FttyUSB0&features=nesting%3D1%2Cfuse%3D1&digest=one";
    assert_eq!(used[0].body, body);
}

#[tokio::test]
async fn name_of_a_template_stays_on_one_line() {
    LazyLock::force(&LOG);
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.respond("POST", &format!("{NODE}/aplinfo"), 200, json!("UPID:x"));
    let wanted = json!({ "storage": "local", "name": "two\nlines-of-log" });
    let path = format!("/api/nodes/{id}/official-templates");
    assert_eq!(admin.send(Method::POST, &path, wanted).await.0, 202);
    let log = String::from_utf8(LOG.lock().unwrap().clone()).unwrap();
    assert!(log.contains("lines-of-log"));
    assert!(!log.lines().any(|line| line.starts_with("lines-of-log")));
}
