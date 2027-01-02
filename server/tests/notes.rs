//! The notes of a node, which are those of Proxmox.

mod support;

use reqwest::Method;
use serde_json::{Value, json};
use support::client::{Client, add};
use support::fake_pve::{FakePve, Recorded};
use support::pdm::{check, complete};
use support::{Admin, TestServer};

const CONFIG: &str = "/nodes/node-a/config";
const ROOT: &str = "root password of the node";

fn digest(letter: &str) -> String {
    letter.repeat(40)
}

fn has(fake: &FakePve, text: &str, letter: &str) {
    let config =
        json!({ "description": text, "digest": digest(letter), "startall-onboot-delay": 5 });
    fake.respond("GET", CONFIG, 200, config);
}

async fn one(server: &TestServer, admin: &Admin<'_>) -> (FakePve, String) {
    let fake = FakePve::start().await;
    complete(&fake, "node-a");
    has(&fake, "# Cellar\n<b>two</b> disks\n", "a");
    fake.set_root(ROOT, None);
    fake.respond("root PUT", CONFIG, 200, Value::Null);
    let id = add(server, admin, &fake, json!({})).await;
    (fake, format!("/api/nodes/{id}/notes"))
}

/// What was sent to change the notes.
fn sent(fake: &FakePve) -> Vec<Recorded> {
    let all = fake.requests().into_iter();
    all.filter(|one| one.method == "PUT").collect()
}

fn change(text: &str, letter: &str) -> Value {
    json!({ "text": text, "digest": digest(letter), "proof": { "password": ROOT } })
}

#[tokio::test]
async fn notes_are_those_of_proxmox() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, notes) = one(&server, &admin).await;
    let wanted = json!({ "text": "# Cellar\n<b>two</b> disks", "digest": digest("a") });
    assert_eq!(admin.get(&notes).await, (200, wanted));

    let (status, body) = admin
        .send(Method::PUT, &notes, change("new & old", "a"))
        .await;
    assert_eq!(status, 200, "{body}");
    assert!(!body.to_string().contains(ROOT));
    let form = format!("description=new+%26+old&digest={}", digest("a"));
    assert_eq!(sent(&fake)[0].body, form);

    // Nothing at all is not a text.
    assert_eq!(
        admin.send(Method::PUT, &notes, change(" \n", "a")).await.0,
        200
    );
    let form = format!("delete=description&digest={}", digest("a"));
    assert_eq!(sent(&fake)[1].body, form);

    // A node that never had a configuration.
    fake.respond("GET", CONFIG, 200, json!({}));
    let nothing = json!({ "text": "", "digest": null });
    assert_eq!(admin.get(&notes).await, (200, nothing));
    let first = json!({ "text": "first", "digest": null, "proof": { "password": ROOT } });
    assert_eq!(admin.send(Method::PUT, &notes, first).await.0, 200);
    assert_eq!(sent(&fake)[2].body, "description=first");
}

#[tokio::test]
async fn changed_elsewhere() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, notes) = one(&server, &admin).await;
    let code = async |body| {
        let (status, body) = admin.send(Method::PUT, &notes, body).await;
        (status, body["error"]["code"].clone())
    };
    let changed = (409, json!("notes_changed"));
    assert_eq!(code(change("x", "b")).await, changed);
    // Someone wrote the first ones while this page was open.
    let first = json!({ "text": "first", "digest": null, "proof": { "password": ROOT } });
    assert_eq!(code(first).await, changed);
    assert!(sent(&fake).is_empty());
    // Or between the look and the change.
    let text = "detected modified configuration - file changed by other user? Try again.";
    fake.respond("root PUT", CONFIG, 500, json!(text));
    assert_eq!(code(change("x", "a")).await, changed);
}

#[tokio::test]
async fn token_never_writes() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, notes) = one(&server, &admin).await;
    let code = async |body| {
        let (status, body) = admin.send(Method::PUT, &notes, body).await;
        assert!(!body.to_string().contains(ROOT));
        (status, body["error"]["code"].clone())
    };
    let bare = json!({ "text": "x", "digest": digest("a") });
    assert_eq!(code(bare).await, (403, json!("root_password_needed")));
    let mut wrong = change("x", "a");
    wrong["proof"]["password"] = json!("no");
    assert_eq!(code(wrong).await.1, json!("root_password_wrong"));
    let long = change(&"é".repeat(32 * 1024 + 1), "a");
    assert_eq!(code(long).await, (422, json!("notes_too_long")));
    assert!(sent(&fake).is_empty());
    assert_eq!(code(change(&"x".repeat(64 * 1024), "a")).await.0, 200);
    let sent = sent(&fake);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].cookie.is_empty() && sent[0].authorization.is_empty());
}

#[tokio::test]
async fn other_programs_only_read() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin).await;
    let full = Client::full(&server, &admin).await;
    let reply = full.get("/nodes/node-a/config?property=description").await;
    assert_eq!(reply.data()["digest"], digest("a"));
    let asked = fake.requests().into_iter().rfind(|one| one.path == CONFIG);
    assert_eq!(asked.unwrap().query, "property=description");
    let remote = "/pve/remotes/node-a/nodes/node-a/config";
    let reply = full.pdm().get(remote).await;
    check(
        "GET /pve/remotes/{remote}/nodes/{node}/config",
        reply.data(),
    );
    assert_eq!(reply.data()["startall-onboot-delay"], 5);

    let form = [("description", "x")];
    assert_eq!(full.send(Method::PUT, CONFIG, &form).await.status, 501);
    assert_eq!(
        full.pdm().send(Method::PUT, remote, &form).await.status,
        501
    );
    assert!(sent(&fake).is_empty());

    let grants = json!([{ "privileges": ["VM.Audit"] }]);
    let some = Client::with(&server, &admin, "some", grants).await;
    assert_eq!(some.get(CONFIG).await.status, 403);
    assert_eq!(some.pdm().get(remote).await.status, 403);
}
