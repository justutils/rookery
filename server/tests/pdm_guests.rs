//! Guests in the format of PDM: what can be read.

mod support;

use serde_json::{Value, json};
use support::client::{Client, add};
use support::fake_pve::FakePve;
use support::pdm::{check, complete};
use support::{Admin, TestServer};

const REMOTE: &str = "/pve/remotes/node-a";
const FORM: &str = "/pve/remotes/{remote}";

async fn one(server: &TestServer, admin: &Admin<'_>) -> (FakePve, i64) {
    let fake = FakePve::start().await;
    complete(&fake, "node-a");
    let id = add(server, admin, &fake, json!({})).await;
    (fake, id)
}

fn asked(fake: &FakePve, path: &str) -> Vec<String> {
    let all = fake.requests().into_iter();
    all.filter(|one| one.path == path)
        .map(|one| one.query)
        .collect()
}

#[tokio::test]
async fn guests_keep_their_id() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin).await;
    let list = json!([{ "vmid": "102", "status": "running", "template": "", "type": "lxc" }]);
    fake.respond("GET", "/nodes/node-a/lxc", 200, list);
    let pdm = Client::full(&server, &admin).await.pdm();
    let reply = pdm.get(&format!("{REMOTE}/lxc?node=node-a")).await;
    let wanted = json!([{ "vmid": 102, "status": "running", "template": false }]);
    assert_eq!(*reply.data(), wanted);
}

#[tokio::test]
async fn answers_have_the_fields_of_pdm() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let _node = one(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    for (kind, vmid) in [("lxc", 102), ("qemu", 101)] {
        let reply = pdm.get(&format!("{REMOTE}/{kind}")).await;
        check(&format!("GET {FORM}/{kind}"), reply.data());
        assert!(reply.data()[0].is_object());
        for (part, query) in [
            ("config", "?state=active"),
            ("snapshot", ""),
            ("status", ""),
            ("rrddata", "?timeframe=hour&cf=AVERAGE"),
        ] {
            let reply = pdm
                .get(&format!("{REMOTE}/{kind}/{vmid}/{part}{query}"))
                .await;
            check(&format!("GET {FORM}/{kind}/{{vmid}}/{part}"), reply.data());
        }
        let reply = pdm.get(&format!("{REMOTE}/{kind}/{vmid}/pending")).await;
        // The description of PDM leaves this one out.
        assert!(reply.data()[0]["key"].is_string());
    }
    let reply = pdm.get(&format!("{REMOTE}/qemu/101/status")).await;
    let status = reply.data();
    assert_eq!(
        (&status["agent"], &status["uptime"]),
        (&json!(true), &json!(60))
    );
    assert_eq!(status["not-in-pdm"], Value::Null);
}

#[tokio::test]
async fn missing_field_is_an_error() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin).await;
    let path = "/nodes/node-a/lxc/102/status/current";
    fake.respond("GET", path, 200, json!({ "vmid": 102 }));
    let pdm = Client::full(&server, &admin).await.pdm();
    let reply = pdm.get(&format!("{REMOTE}/lxc/102/status")).await;
    let (status, text) = reply.plain();
    assert_eq!(status, 400);
    assert!(text.starts_with("the node did not send '"), "{text}");
}

#[tokio::test]
async fn state_of_the_configuration() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let path = format!("{REMOTE}/lxc/102/config");
    for (query, wanted) in [
        ("", ""),
        ("?state=pending", ""),
        ("?state=active", "current=1"),
        ("?state=active&snapshot=before", "current=1&snapshot=before"),
    ] {
        fake.forget_requests();
        pdm.get(&format!("{path}{query}")).await.data();
        let asked = asked(&fake, "/nodes/node-a/lxc/102/config");
        assert!(asked.contains(&wanted.to_owned()), "{query}: {asked:?}");
    }
    let reply = pdm.get(&format!("{path}?state=other")).await;
    assert_eq!(reply.status, 400);
}

#[tokio::test]
async fn history_has_the_names_of_pdm() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin).await;
    let client = Client::full(&server, &admin).await;
    let path = format!("{REMOTE}/lxc/102/rrddata");
    let query = "timeframe=hour&cf=AVERAGE";
    let reply = client.pdm().get(&format!("{path}?{query}")).await;
    let wanted = json!([
        { "time": 1_800_000_000, "cpu-current": 0.5, "cpu-max": 2, "mem-used": 1000.5,
          "mem-total": 2000, "disk-used": 5, "disk-total": 10, "net-in": 1.5, "net-out": 2,
          "disk-read": 3, "disk-write": 4 },
        { "time": 1_800_000_060 },
    ]);
    assert_eq!(*reply.data(), wanted);
    let real = "/nodes/node-a/lxc/102/rrddata";
    let asked = asked(&fake, real);
    assert!(asked.contains(&query.to_owned()), "{asked:?}");
    let reply = client.pdm().get(&format!("{path}?timeframe=hour")).await;
    let text = "parameter verification failed - 'cf': property is missing and it is not optional";
    assert_eq!(reply.plain(), (400, text));
    // Proxmox VE has it too, with its own names.
    let path = format!("/nodes/node-a/lxc/1000102/rrddata?{query}");
    assert_eq!(client.get(&path).await.data()[0]["cpu"], 0.5);
}

#[tokio::test]
async fn node_must_match() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    fake.forget_requests();
    let reply = pdm
        .get(&format!("{REMOTE}/lxc/102/pending?node=node-b"))
        .await;
    assert_eq!(reply.status, 400);
    let asked = asked(&fake, "/nodes/node-a/lxc/102/pending");
    assert_eq!(asked, Vec::<String>::new());
    for bad in ["1000102x", "99", "0102", "-1"] {
        let reply = pdm.get(&format!("{REMOTE}/lxc/{bad}/pending")).await;
        assert_eq!(reply.status, 400, "{bad}");
    }
    let reply = pdm.get("/pve/remotes/node-z/lxc/102/pending").await;
    assert_eq!(reply.plain(), (404, "no such remote 'node-z'"));
}

#[tokio::test]
async fn token_for_a_guest_sees_only_it() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (_fake, id) = one(&server, &admin).await;
    let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.Audit"] }]);
    let client = Client::with(&server, &admin, "one", grants).await.pdm();
    let ids = |list: &Value| -> Vec<Value> {
        let list = list.as_array().unwrap().iter();
        list.map(|guest| guest["vmid"].clone()).collect()
    };
    let reply = client.get(&format!("{REMOTE}/lxc")).await;
    assert_eq!(ids(reply.data()), [102]);
    let reply = client.get(&format!("{REMOTE}/qemu")).await;
    assert_eq!(ids(reply.data()), Vec::<Value>::new());
    client.get(&format!("{REMOTE}/lxc/102/config")).await.data();
    let refused = (403, "permission check failed");
    for path in [
        "/pve/remotes/node-a/qemu/101/config",
        "/pve/remotes/node-a/lxc/103/config",
        "/pve/remotes/node-z/lxc/102/config",
        "/pve/remotes/node-z/lxc",
    ] {
        assert_eq!(client.get(path).await.plain(), refused, "{path}");
    }
}
