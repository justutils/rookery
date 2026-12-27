//! Many nodes seen as one cluster.

mod support;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::client::{Client, add, until};
use support::fake_pve::FakePve;
use support::{Admin, TestServer};

struct Two {
    a: FakePve,
    b: FakePve,
    ids: [i64; 2],
}

async fn two(server: &TestServer, admin: &Admin<'_>) -> Two {
    let (a, b) = tokio::join!(FakePve::start(), FakePve::named("node-b"));
    let ids = [
        add(server, admin, &a, json!({})).await,
        add(server, admin, &b, json!({})).await,
    ];
    Two { a, b, ids }
}

fn find<'a>(list: &'a Value, id: &str) -> &'a Value {
    let mut entries = list.as_array().unwrap().iter();
    entries
        .find(|entry| entry["id"] == id)
        .unwrap_or(&Value::Null)
}

fn ids(list: &Value) -> BTreeSet<&str> {
    let entries = list.as_array().unwrap().iter();
    entries.map(|entry| entry["id"].as_str().unwrap()).collect()
}

fn one_is_off(server: &TestServer) -> bool {
    let nodes = json!(server.state.poller.snapshot());
    let mut nodes = nodes.as_array().unwrap().iter();
    nodes.any(|node| node["view"]["state"] == "off")
}

#[tokio::test]
async fn resources_have_no_double_id() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let _two = two(&server, &admin).await;
    let client = Client::full(&server, &admin).await;
    let reply = client.get("/cluster/resources").await;
    let list = reply.data();
    let expected = [
        "lxc/1000102",
        "lxc/2000102",
        "node/node-a",
        "node/node-b",
        "qemu/1000101",
        "qemu/2000101",
        "storage/node-a/local",
        "storage/node-b/local",
    ];
    assert_eq!(ids(list), BTreeSet::from(expected));
    let guest = find(list, "qemu/2000101");
    assert_eq!(
        (&guest["vmid"], &guest["node"]),
        (&json!(2_000_101), &json!("node-b"))
    );
    assert_eq!(
        (&guest["netin"], &guest["uptime"]),
        (&json!(101), &json!(500))
    );

    let reply = client.get("/cluster/resources?type=vm").await;
    assert_eq!(reply.data().as_array().unwrap().len(), 4);
    let reply = client.get("/cluster/resources?type=node").await;
    assert_eq!(
        ids(reply.data()),
        BTreeSet::from(["node/node-a", "node/node-b"])
    );
    let reply = client.get("/cluster/resources?type=sdn").await;
    assert_eq!(reply.data(), &json!([]));
    let reply = client.get("/cluster/resources?type=other").await;
    assert_eq!(reply.error(), (400, "Parameter verification failed."));
}

#[tokio::test]
async fn node_that_is_off_stays_offline() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let client = Client::full(&server, &admin).await;
    two.b.stop();
    let offline =
        json!({ "id": "node/node-b", "node": "node-b", "type": "node", "status": "offline" });
    let guest = json!({
        "id": "lxc/2000102", "vmid": 2_000_102, "node": "node-b", "type": "lxc", "status": "unknown",
    });
    // Before and after Rookery itself has seen that it is off.
    for round in 0..2 {
        let reply = client.get("/cluster/resources").await;
        assert_eq!(find(reply.data(), "node/node-b"), &offline, "{round}");
        assert_eq!(find(reply.data(), "lxc/2000102"), &guest, "{round}");
        assert_eq!(find(reply.data(), "node/node-a")["status"], "online");
        until(|| one_is_off(&server)).await;
    }
    let reply = client.get("/nodes").await;
    let mut entry = find(reply.data(), "node/node-b").clone();
    assert!(entry["ssl_fingerprint"].is_string());
    entry.as_object_mut().unwrap().remove("ssl_fingerprint");
    assert_eq!(entry, offline);
    assert_eq!(find(reply.data(), "node/node-a")["maxcpu"], 8);
}

#[tokio::test]
async fn slow_node_does_not_stop_the_others() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let client = Client::full(&server, &admin).await;
    let slow = Duration::from_secs(20);
    two.b
        .respond_after(slow, "GET", "/cluster/resources", 200, json!([]));
    let start = Instant::now();
    let reply = client.get("/cluster/resources").await;
    assert!(start.elapsed() < Duration::from_secs(6));
    assert_eq!(find(reply.data(), "node/node-b")["status"], "offline");
    assert_eq!(find(reply.data(), "lxc/1000102")["status"], "running");
}

#[tokio::test]
async fn version_is_the_lowest() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let client = Client::full(&server, &admin).await;
    let newer = json!({ "version": "9.10.1", "release": "9.10", "repoid": "b" });
    two.a.respond("GET", "/version", 200, newer);
    let older = json!({ "version": "9.2.4", "release": "9.2", "repoid": "a" });
    two.b.respond("GET", "/version", 200, older.clone());
    assert_eq!(client.get("/version").await.data(), &older);
    two.b.stop();
    assert_eq!(client.get("/version").await.data()["version"], "9.10.1");
    two.a.stop();
    assert_eq!(client.get("/version").await.status, 595);
}

#[tokio::test]
async fn status_is_a_cluster() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let client = Client::full(&server, &admin).await;
    two.b.stop();
    until(|| one_is_off(&server)).await;
    let reply = client.get("/cluster/status").await;
    assert_eq!(
        reply.data(),
        &json!([
            { "type": "cluster", "id": "cluster", "name": "rookery", "nodes": 2, "version": 1, "quorate": 1 },
            { "type": "node", "id": "node/node-a", "name": "node-a", "nodeid": 1, "local": 1, "online": 1, "ip": "127.0.0.1", "level": "" },
            { "type": "node", "id": "node/node-b", "name": "node-b", "nodeid": 2, "local": 0, "online": 0, "ip": "127.0.0.1", "level": "" },
        ])
    );
}

#[tokio::test]
async fn small_token_sees_little() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let grants = json!([{ "node_id": two.ids[1], "vmid": 102, "privileges": ["VM.Audit"] }]);
    let client = Client::with(&server, &admin, "one", grants).await;
    let reply = client.get("/access/permissions").await;
    assert_eq!(reply.data(), &json!({ "/vms/2000102": { "VM.Audit": 1 } }));
    let reply = client.get("/cluster/resources").await;
    let list = reply.data();
    let expected = ["lxc/2000102", "node/node-a", "node/node-b"];
    assert_eq!(ids(list), BTreeSet::from(expected));
    // As in Proxmox, everybody sees the names of the nodes.
    let node = json!({
        "id": "node/node-a", "type": "node", "node": "node-a", "status": "online", "level": "",
        "cgroup-mode": 2,
    });
    assert_eq!(find(list, "node/node-a"), &node);
    let reply = client.get("/nodes").await;
    assert_eq!(find(reply.data(), "node/node-a")["cpu"], Value::Null);
}

#[tokio::test]
async fn permissions_are_told_like_proxmox() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let grants = json!([
        { "privileges": ["VM.Audit"] },
        { "node_id": two.ids[1], "privileges": ["Sys.Audit"] },
        { "node_id": two.ids[0], "vmid": 102, "privileges": ["VM.PowerMgmt"] },
    ]);
    let client = Client::with(&server, &admin, "one", grants).await;
    let reply = client.get("/access/permissions").await;
    let found = reply.data();
    for path in ["/", "/nodes", "/storage", "/vms"] {
        assert_eq!(found[path], json!({ "VM.Audit": 1 }), "{path}");
    }
    assert_eq!(
        found["/nodes/node-b"],
        json!({ "Sys.Audit": 1, "VM.Audit": 1 })
    );
    assert_eq!(
        found["/vms/1000102"],
        json!({ "VM.Audit": 1, "VM.PowerMgmt": 1 })
    );
}

#[tokio::test]
async fn double_name_is_served_once() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (a, b) = tokio::join!(FakePve::start(), FakePve::start());
    add(&server, &admin, &a, json!({})).await;
    add(&server, &admin, &b, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let reply = client.get("/cluster/resources?type=node").await;
    assert_eq!(ids(reply.data()), BTreeSet::from(["node/node-a"]));
    let reply = client.get("/nodes/node-a/lxc/2000102/config").await;
    assert_eq!(reply.status, 500);
}
