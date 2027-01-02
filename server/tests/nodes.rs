mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::{FakePve, SECRET};
use support::{TestServer, node_input};

#[tokio::test]
async fn routes_need_a_login() {
    let server = TestServer::start().await;
    server.set_up().await;
    assert_eq!(server.get("/api/nodes").await.status(), 401);
    let probe = server.post("/api/nodes/probe", json!({ "host": "192.0.2.10" }));
    assert_eq!(probe.await.status(), 401);
}

#[tokio::test]
async fn probe_reads_the_fingerprint() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let port = fake.endpoint().port;
    let host = format!("https://127.0.0.1:{port}/");
    let (status, body) = admin
        .send(Method::POST, "/api/nodes/probe", json!({ "host": host }))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "host": "127.0.0.1", "port": port, "fingerprint": fake.fingerprint() })
    );
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn probe_names_the_port_that_is_closed() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let port = fake.endpoint().port;
    fake.stop();
    let host = json!({ "host": format!("127.0.0.1:{port}") });
    let (status, body) = admin.send(Method::POST, "/api/nodes/probe", host).await;
    assert_eq!(status, 502);
    assert_eq!(body["error"]["code"], "no_node_there");
    assert_eq!(body["error"]["message"], format!("127.0.0.1:{port}"));
}

#[tokio::test]
async fn adds_a_standalone_node() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(&fake))
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["node"]["name"], "Node A");
    assert_eq!(body["node"]["pve_node"], "node-a");
    assert_eq!(body["node"]["mode"], "on_demand");
    assert_eq!(body["node"]["mac"], "02:00:00:00:00:01");
    assert_eq!(body["missing_privileges"], json!([]));
    assert!(!body.to_string().contains(SECRET));

    let (_, list) = admin.get("/api/nodes").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains(SECRET));

    let stored: Vec<u8> = server
        .state
        .db
        .call(|c| Ok(c.query_row("SELECT token_secret FROM nodes", [], |r| r.get(0))?))
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(SECRET));
}

#[tokio::test]
async fn refused_nodes_are_not_saved() {
    let cluster = json!([
        { "type": "cluster", "id": "cluster", "name": "lab" },
        { "type": "node", "id": "node/node-a", "name": "node-a", "local": 1 },
    ]);
    let no_audit = json!({ "/nodes": { "Sys.PowerMgmt": 1 } });
    let cases = [
        ("/cluster/status", cluster, "cluster_member"),
        (
            "/version",
            json!({ "version": "9.0.11" }),
            "unsupported_version",
        ),
        ("/access/permissions", no_audit, "missing_audit"),
    ];
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    for (path, data, code) in cases {
        let fake = FakePve::start().await;
        fake.respond("GET", path, 200, data);
        let (status, body) = admin
            .send(Method::POST, "/api/nodes", node_input(&fake))
            .await;
        assert_eq!((status, &body["error"]["code"]), (422, &json!(code)));
    }
    assert_eq!(admin.get("/api/nodes").await.1, json!([]));
}

#[tokio::test]
async fn root_token_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut input = node_input(&fake);
    input["token_id"] = json!("root@pam!x");
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (422, &json!("root_token"))
    );
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn old_token_lists_what_it_lacks() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    // The role of stage 2.
    let permissions = json!({ "/": {
        "Sys.Audit": 1, "Sys.PowerMgmt": 1, "Sys.Syslog": 1, "VM.Audit": 1, "Datastore.Audit": 1,
    } });
    fake.respond("GET", "/access/permissions", 200, permissions);
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(&fake))
        .await;
    assert_eq!(status, 201);
    assert_eq!(
        body["missing_privileges"],
        json!([
            { "path": "/vms", "privilege": "VM.PowerMgmt" },
            { "path": "/vms", "privilege": "VM.Console" },
            { "path": "/vms", "privilege": "VM.Snapshot" },
            { "path": "/vms", "privilege": "VM.GuestAgent.Audit" },
            { "path": "/vms", "privilege": "VM.Config.Options" },
            { "path": "/vms", "privilege": "VM.Config.CPU" },
            { "path": "/vms", "privilege": "VM.Config.Memory" },
            { "path": "/vms", "privilege": "VM.Config.Network" },
            { "path": "/vms", "privilege": "VM.Allocate" },
            { "path": "/vms", "privilege": "VM.Clone" },
            { "path": "/vms", "privilege": "VM.Config.Disk" },
            { "path": "/vms", "privilege": "VM.Config.HWType" },
            { "path": "/vms", "privilege": "VM.Config.Cloudinit" },
            { "path": "/storage", "privilege": "Datastore.AllocateSpace" },
            { "path": "/storage", "privilege": "Datastore.AllocateTemplate" },
            { "path": "/sdn", "privilege": "SDN.Use" },
        ])
    );
}

#[tokio::test]
async fn same_name_or_address_is_refused() {
    let server = TestServer::start().await;
    let (first, second) = (FakePve::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let add = |input: Value| admin.send(Method::POST, "/api/nodes", input);
    assert_eq!(add(node_input(&first)).await.0, 201);

    let (status, body) = add(node_input(&second)).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("name_taken"))
    );

    let mut input = node_input(&first);
    input["name"] = json!("Other");
    let (status, body) = add(input).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("address_taken"))
    );
}

async fn add(admin: &support::Admin<'_>, input: Value) -> String {
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
    assert_eq!(status, 201, "{body}");
    format!("/api/nodes/{}", body["node"]["id"])
}

#[tokio::test]
async fn rename_works_while_node_is_off() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let url = add(&admin, node_input(&fake)).await;
    fake.stop();

    let mut input = node_input(&fake);
    input["name"] = json!("Renamed");
    input["mode"] = json!("always");
    input["mac"] = Value::Null;
    input.as_object_mut().unwrap().remove("token_secret");
    input.as_object_mut().unwrap().remove("fingerprint");
    let (status, body) = admin.send(Method::PUT, &url, input).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["node"]["name"], "Renamed");
    assert_eq!(body["node"]["mac"], Value::Null);
}

#[tokio::test]
async fn new_host_needs_new_fingerprint() {
    let server = TestServer::start().await;
    let (old, new) = (FakePve::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let url = add(&admin, node_input(&old)).await;

    let mut input = node_input(&new);
    input.as_object_mut().unwrap().remove("token_secret");
    let mut unconfirmed = input.clone();
    unconfirmed.as_object_mut().unwrap().remove("fingerprint");
    let (status, body) = admin.send(Method::PUT, &url, unconfirmed).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("fingerprint_required"))
    );
    assert!(new.requests().is_empty());

    // The saved secret never goes to another address.
    let (status, body) = admin.send(Method::PUT, &url, input.clone()).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (422, &json!("secret_required"))
    );
    assert!(new.requests().is_empty());

    input["token_secret"] = json!(SECRET);
    let (status, body) = admin.send(Method::PUT, &url, input).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        new.requests()[0].authorization,
        format!("PVEAPIToken=user@pve!panel={SECRET}")
    );
}

#[tokio::test]
async fn new_token_needs_its_secret() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let url = add(&admin, node_input(&fake)).await;
    let mut input = node_input(&fake);
    input["token_id"] = json!("user@pve!other");
    input.as_object_mut().unwrap().remove("token_secret");
    let (status, body) = admin.send(Method::PUT, &url, input).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (422, &json!("invalid_token"))
    );
}

#[tokio::test]
async fn second_panel_host_replaces_first() {
    let server = TestServer::start().await;
    let (first, second) = (FakePve::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    for (fake, name) in [(&first, "A"), (&second, "B")] {
        let mut input = node_input(fake);
        input["name"] = json!(name);
        input["hosts_panel"] = json!(true);
        add(&admin, input).await;
    }
    let (_, list) = admin.get("/api/nodes").await;
    let hosts: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(support::node_of)
        .filter(|node| node["hosts_panel"] == true)
        .map(|node| node["name"].clone())
        .collect();
    assert_eq!(hosts, [json!("B")]);
}

#[tokio::test]
async fn delete_sends_nothing_to_proxmox() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let url = add(&admin, node_input(&fake)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(admin.send(Method::DELETE, &url, Value::Null).await.0, 204);
    assert_eq!(admin.send(Method::DELETE, &url, Value::Null).await.0, 404);
    // A poll may have been on its way. After it, nothing.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let requests = fake.requests();
    assert!(requests.iter().all(|request| request.method == "GET"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.requests().len(), requests.len());
    assert_eq!(admin.get("/api/nodes").await.1, json!([]));
}

async fn add_with(admin: &support::Admin<'_>, fake: &FakePve, more: Value) -> (u16, Value) {
    let mut input = node_input(fake);
    input["name"] = json!(format!("Node {}", fake.endpoint().port));
    for (key, value) in more.as_object().unwrap() {
        input[key] = value.clone();
    }
    admin.send(Method::POST, "/api/nodes", input).await
}

#[tokio::test]
async fn nodes_get_the_next_prefix() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (a, b, c) = tokio::join!(FakePve::start(), FakePve::start(), FakePve::start());
    assert_eq!(
        add_with(&admin, &a, json!({})).await.1["node"]["api_prefix"],
        1
    );
    let (_, second) = add_with(&admin, &b, json!({})).await;
    assert_eq!(second["node"]["api_prefix"], 2);
    let path = format!("/api/nodes/{}", second["node"]["id"]);
    admin.send(Method::DELETE, &path, json!({})).await;
    // Scripts may still use the IDs of the removed node.
    assert_eq!(
        add_with(&admin, &b, json!({})).await.1["node"]["api_prefix"],
        3
    );
    // The last number is used, so the first free one follows.
    let (_, last) = add_with(&admin, &c, json!({ "api_prefix": 999 })).await;
    assert_eq!(last["node"]["api_prefix"], 999);
    let d = FakePve::start().await;
    assert_eq!(
        add_with(&admin, &d, json!({})).await.1["node"]["api_prefix"],
        2
    );
}

#[tokio::test]
async fn prefix_and_api_name_are_checked() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (a, b) = tokio::join!(FakePve::start(), FakePve::start());
    add_with(&admin, &a, json!({})).await;
    for (more, status, code) in [
        (json!({ "api_prefix": 0 }), 422, "invalid_prefix"),
        (json!({ "api_prefix": 1000 }), 422, "invalid_prefix"),
        (json!({ "api_prefix": 1 }), 409, "prefix_taken"),
        (json!({ "api_name": "a.b" }), 422, "invalid_api_name"),
        (json!({ "api_name": "-a" }), 422, "invalid_api_name"),
        (json!({ "api_name": "NODE-A" }), 409, "api_name_taken"),
    ] {
        let (found, body) = add_with(&admin, &b, more.clone()).await;
        assert_eq!(
            (found, &body["error"]["code"]),
            (status, &json!(code)),
            "{more}"
        );
    }
    let (status, body) = add_with(&admin, &b, json!({ "api_name": "node-two" })).await;
    assert_eq!(status, 201, "{body}");
    let path = format!("/api/nodes/{}", body["node"]["id"]);

    // An edit that says nothing about them changes nothing.
    let mut input = node_input(&b);
    input["name"] = json!("Renamed");
    let (status, body) = admin.send(Method::PUT, &path, input.clone()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["node"]["api_prefix"], 2);
    assert_eq!(body["node"]["api_name"], "node-two");

    input["api_prefix"] = json!(40);
    input["api_name"] = json!("");
    let (_, body) = admin.send(Method::PUT, &path, input.clone()).await;
    assert_eq!(body["node"]["api_prefix"], 40);
    assert_eq!(body["node"]["api_name"], Value::Null);
    input["api_prefix"] = json!(1);
    let (status, body) = admin.send(Method::PUT, &path, input).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("prefix_taken"))
    );
}

#[tokio::test]
async fn group_is_saved_and_checked() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let fake = FakePve::start().await;
    let long = "x".repeat(61);
    for wrong in ["a/b", "a\u{7}b", &long] {
        let (status, body) = add_with(&admin, &fake, json!({ "group": wrong })).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (422, &json!("invalid_group")),
            "{wrong:?}"
        );
    }
    let (status, body) = add_with(&admin, &fake, json!({ "group": "  Living room " })).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["node"]["group"], "Living room");
    let path = format!("/api/nodes/{}", body["node"]["id"]);

    // An edit that says nothing about it changes nothing.
    let mut input = node_input(&fake);
    let (_, body) = admin.send(Method::PUT, &path, input.clone()).await;
    assert_eq!(body["node"]["group"], "Living room");
    assert_eq!(
        admin.get("/api/nodes").await.1[0]["node"]["group"],
        "Living room"
    );
    input["group"] = json!(" ");
    let (_, body) = admin.send(Method::PUT, &path, input).await;
    assert_eq!(body["node"]["group"], Value::Null);
}
