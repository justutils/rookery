//! The API that looks like Proxmox: who may enter, and what comes from one node.

mod support;

use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Value, json};
use support::TestServer;
use support::client::{Client, add, http1, reply, until};
use support::fake_pve::{FakePve, SECRET};

const NODE: &str = "/nodes/node-a";

fn fixture(name: &str) -> Value {
    let path = format!(
        "{}/tests/fixtures/pve/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Marks what the client asks. Rookery reads the same addresses by itself, at any moment.
const MARK: &str = "snapshot=mark";

fn marked(fake: &FakePve) -> Vec<String> {
    let asked = fake.requests().into_iter();
    asked
        .filter(|one| one.query.contains(MARK))
        .map(|one| one.path)
        .collect()
}

#[tokio::test]
async fn wrong_token_waits() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let url = server.url("/api2/json/nodes/node-a/apt/versions");
    let unknown = server.url("/api2/json/nothing");
    fake.forget_requests();
    for (url, header, text) in [
        (&url, String::new(), "No ticket"),
        (
            &url,
            client.header.replace("full", "other"),
            "invalid token value!",
        ),
        (&url, format!("{}0", client.header), "invalid token value!"),
        (&unknown, "Bearer x".to_owned(), "No ticket"),
    ] {
        let start = Instant::now();
        let request = http1().get(url).header("authorization", header);
        let reply = reply(request.send().await.unwrap()).await;
        assert_eq!(reply.error(), (401, text));
        assert_eq!(reply.body, Value::Null);
        assert!(start.elapsed() >= Duration::from_millis(200));
    }
    // The attempts do not lock out the administrator.
    let login = server.post("/api/login", json!({ "password": support::PASSWORD }));
    assert_eq!(login.await.status(), 204);
    let asked = fake.requests();
    assert!(!asked.iter().any(|one| one.path.ends_with("/apt/versions")));
}

#[tokio::test]
async fn each_door_has_its_own_key() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let client = Client::full(&server, &admin).await;
    let (status, _) = admin.get("/api2/json/version").await;
    assert_eq!(status, 401);
    let request = http1().get(server.url("/api/nodes"));
    let request = request.header("authorization", &client.header);
    assert_eq!(request.send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn answers_look_like_proxmox() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let reply = client.get(&format!("{NODE}/status")).await;
    assert_eq!(reply.data(), &fixture("node-status"));
    let header = |name: &str| reply.headers.get(name).map(|value| value.to_str().unwrap());
    assert_eq!(header("server"), Some("pve-api-daemon/3.0"));
    assert_eq!(
        header("content-type"),
        Some("application/json;charset=UTF-8")
    );
    assert_eq!(header("cache-control"), Some("max-age=0"));
    assert_eq!(header("pragma"), Some("no-cache"));
    for ours in [
        "content-security-policy",
        "x-frame-options",
        "referrer-policy",
    ] {
        assert_eq!(header(ours), None);
    }

    for (path, method, text) in [
        (
            "/nodes/node-a/firewall/rules",
            Method::GET,
            "Method 'GET /nodes/node-a/firewall/rules' not implemented",
        ),
        (
            "/version",
            Method::POST,
            "Method 'POST /version' not implemented",
        ),
        (
            "/nodes/node-a/lxc",
            Method::POST,
            "Method 'POST /nodes/node-a/lxc' not implemented",
        ),
    ] {
        assert_eq!(client.send(method, path, &[]).await.error(), (501, text));
    }
    for path in ["/api2", "/api2/", "/api2/json%2Fversion"] {
        let request = http1()
            .get(server.url(path))
            .header("authorization", &client.header);
        let found = support::client::reply(request.send().await.unwrap()).await;
        assert_eq!(
            (found.status, &*found.reason),
            (501, "no such uri"),
            "{path}"
        );
    }
}

#[tokio::test]
async fn missing_privilege_is_named() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake, json!({ "api_prefix": 2 })).await;
    let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.Audit"] }]);
    let client = Client::with(&server, &admin, "one", grants).await;
    for (path, text) in [
        (
            "/status",
            "Permission check failed (/nodes/node-a, Sys.Audit)",
        ),
        (
            "/apt/update",
            "Permission check failed (/nodes/node-a, Sys.Audit|Sys.Modify)",
        ),
        (
            "/lxc/2000104/config",
            "Permission check failed (/vms/2000104, VM.Audit)",
        ),
        (
            "/qemu/2000101/config",
            "Permission check failed (/vms/2000101, VM.Audit)",
        ),
        // It says nothing about which guests exist.
        (
            "/lxc/2000999/config",
            "Permission check failed (/vms/2000999, VM.Audit)",
        ),
        (
            "/lxc/102/config",
            "Permission check failed (/vms/102, VM.Audit)",
        ),
    ] {
        let mark = if path.ends_with("/config") { MARK } else { "" };
        let reply = client.get(&format!("{NODE}{path}?{mark}")).await;
        assert_eq!(reply.error(), (403, text));
    }
    let reply = client.get("/cluster/status").await;
    assert_eq!(
        reply.error(),
        (403, "Permission check failed (/, Sys.Audit)")
    );
    assert_eq!(marked(&fake), [""; 0]);
    let allowed = format!("{NODE}/lxc/2000102/config?{MARK}");
    assert_eq!(client.get(&allowed).await.status, 200);
    assert_eq!(marked(&fake), ["/nodes/node-a/lxc/102/config"]);
}

#[tokio::test]
async fn parameters_are_listed() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let journal = format!("{NODE}/journal");
    let reply = client
        .get(&format!("{journal}?lastentries=50&since=5&node=node-a"))
        .await;
    assert_eq!(reply.data(), &fixture("journal"));
    let sent = fake.requests().into_iter().rev();
    let sent = sent.clone().find(|one| one.path == journal).unwrap();
    assert_eq!(sent.query, "lastentries=50&since=5");

    fake.forget_requests();
    let reply = client.get(&format!("{journal}?download=1&since=5")).await;
    assert_eq!(reply.error(), (400, "Parameter verification failed."));
    let text =
        "property is not defined in schema and the schema does not allow additional properties";
    assert_eq!(reply.body["errors"], json!({ "download": text }));
    let reply = client.get(&format!("{journal}?node=node-b")).await;
    assert_eq!(reply.error(), (400, "Parameter verification failed."));
    let text = "duplicate parameter (already defined in URI) with conflicting values!";
    assert_eq!(reply.body["errors"], json!({ "node": text }));
    assert!(!fake.requests().iter().any(|one| one.path == journal));
}

#[tokio::test]
async fn strange_addresses_are_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    for path in [
        "/nodes/node-a%2Fstatus",
        "/nodes/node-a/lxc/1000102%2F..%2F1000104/config",
        "/nodes/node-a/lxc/1000102%00/config",
        "/nodes/node-a/tasks/UPID%3A..%2F..%2Fstatus/log",
        "/nodes/node-a/%zz",
    ] {
        let reply = client.get(&format!("{path}?{MARK}")).await;
        assert!(reply.status >= 400, "{path}: {}", reply.body);
    }
    assert_eq!(marked(&fake), [""; 0]);
    // The mark does arrive with a good address.
    client
        .get(&format!("/nodes/node-a/lxc/1000102/config?{MARK}"))
        .await;
    assert_eq!(marked(&fake), ["/nodes/node-a/lxc/102/config"]);
}

#[tokio::test]
async fn unknown_node_has_no_address() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let text = "hostname lookup 'node-z' failed - failed to get address info for: node-z: Name or service not known";
    assert_eq!(
        client.get("/nodes/node-z/status").await.error(),
        (500, text)
    );
    let grants = json!([{ "node_id": id, "privileges": ["Sys.Audit"] }]);
    let client = Client::with(&server, &admin, "one", grants).await;
    let text = "Permission check failed (/nodes/node-z, Sys.Audit)";
    assert_eq!(
        client.get("/nodes/node-z/status").await.error(),
        (403, text)
    );
}

#[tokio::test]
async fn silent_node_gives_595() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    fake.stop();
    let path = format!("{NODE}/apt/versions");
    assert_eq!(client.get(&path).await.status, 595);
    until(|| {
        let nodes = json!(server.state.poller.snapshot());
        nodes[0]["view"]["state"] == "off"
    })
    .await;
    assert_eq!(client.get(&path).await.error(), (595, "No route to host"));
}

#[tokio::test]
async fn errors_of_the_node_pass_on() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let more = json!({ "api_prefix": 7, "api_name": "main" });
    add(&server, &admin, &fake, more).await;
    let client = Client::full(&server, &admin).await;
    let path = format!("{NODE}/lxc/102/config");
    for (found, shown) in [
        (
            "Configuration file 'nodes/node-a/lxc/102.conf' does not exist",
            "Configuration file 'nodes/main/lxc/7000102.conf' does not exist",
        ),
        ("CT 102 already running", "CT 7000102 already running"),
        (
            "unable to read 'vm-102-disk-0' in 102 seconds",
            "unable to read 'vm-102-disk-0' in 102 seconds",
        ),
        ("CT 1021 is another one", "CT 1021 is another one"),
        (
            "Permission check failed (/vms/102, VM.Audit)",
            "Permission check failed (/vms/7000102, VM.Audit)",
        ),
    ] {
        fake.respond("GET", &path, 500, json!(found));
        let reply = client.get("/nodes/main/lxc/7000102/config").await;
        assert_eq!(reply.error(), (500, shown));
    }
    // Its token is not good. That is no fault of the client.
    fake.respond("GET", &path, 401, json!("invalid token value!"));
    let reply = client.get("/nodes/main/lxc/7000102/config").await;
    assert_eq!(reply.error(), (500, "authentication failure"));
    assert!(!reply.body.to_string().contains(SECRET));
}

#[tokio::test]
async fn answers_change_only_names_and_ids() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let more = json!({ "api_prefix": 2, "api_name": "main" });
    add(&server, &admin, &fake, more).await;
    let client = Client::full(&server, &admin).await;
    for (path, name) in [
        ("rrddata?timeframe=hour", "rrddata-hour"),
        ("storage", "storage"),
        ("apt/update", "apt-update"),
        ("apt/versions", "apt-versions"),
        ("lxc/2000102/config", "lxc-config"),
        ("lxc/2000102/pending", "lxc-pending"),
        ("lxc/2000102/interfaces", "lxc-interfaces"),
        ("lxc/2000102/snapshot", "lxc-snapshots"),
        ("qemu/2000101/config", "qemu-config"),
        ("qemu/2000101/pending", "qemu-pending"),
        ("qemu/2000101/snapshot", "qemu-snapshots"),
        (
            "qemu/2000101/agent/network-get-interfaces",
            "agent-interfaces",
        ),
    ] {
        let reply = client.get(&format!("/nodes/main/{path}")).await;
        assert_eq!(reply.data(), &fixture(name), "{path}");
    }

    let mut guests = fixture("lxc");
    guests[0]["vmid"] = json!("2000102");
    guests[1]["vmid"] = json!(2_000_104);
    assert_eq!(client.get("/nodes/main/lxc").await.data(), &guests);

    let current = json!({
        "vmid": 101, "name": "guest-101", "status": "running", "pid": 101, "uptime": 101,
        "maxmem": 101, "ha": { "managed": 0 },
    });
    let path = format!("{NODE}/qemu/101/status/current");
    fake.respond("GET", &path, 200, current.clone());
    let reply = client.get("/nodes/main/qemu/2000101/status/current").await;
    let mut expected = current;
    expected["vmid"] = json!(2_000_101);
    assert_eq!(reply.data(), &expected);

    let path = format!("{NODE}/qemu/101/feature");
    let nodes = json!({ "hasFeature": 1, "nodes": ["node-a"] });
    fake.respond("GET", &path, 200, nodes);
    let reply = client
        .get("/nodes/main/qemu/2000101/feature?feature=clone")
        .await;
    assert_eq!(reply.data()["nodes"], json!(["main"]));

    let reply = client.get("/nodes/main/tasks?limit=50").await;
    let tasks = reply.data().as_array().unwrap();
    let found = fixture("tasks");
    assert_eq!(tasks.len(), found.as_array().unwrap().len());
    let start = tasks.iter().find(|one| one["type"] == "qmstart").unwrap();
    assert_eq!(
        start["upid"],
        "UPID:main:00000004:00000028:6B49D0D4:qmstart:2000101:user@pve:"
    );
    assert_eq!(
        (&start["id"], &start["node"]),
        (&json!("2000101"), &json!("main"))
    );
    assert_eq!(
        (&start["pid"], &start["starttime"]),
        (&json!(4), &json!(1_799_999_700))
    );
}

#[tokio::test]
async fn tasks_are_followed_by_their_new_id() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({ "api_prefix": 2 })).await;
    let client = Client::full(&server, &admin).await;
    let real = "UPID:node-a:0000000A:00000001:6B49D200:vzstart:102:user@pve!panel:";
    let shown = real.replace(":102:", ":2000102:");
    fake.respond(
        "GET",
        &format!("{NODE}/tasks/{real}/status"),
        200,
        fixture("task-status"),
    );
    fake.respond(
        "GET",
        &format!("{NODE}/tasks/{real}/log"),
        200,
        json!([
            { "n": 1, "t": format!("starting CT 102: {real}") },
            { "n": 2, "t": "unable to stop VM '101' - project 4096, vm-102-disk-0, VM 1000000" },
            { "n": 3, "t": "TASK OK" },
        ]),
    );
    let reply = client.get(&format!("{NODE}/tasks/{shown}/status")).await;
    let mut expected = fixture("task-status");
    expected["id"] = json!("2000102");
    expected["upid"] = json!(shown);
    assert_eq!(reply.data(), &expected);
    let escaped = shown.replace(':', "%3A");
    let reply = client
        .get(&format!("{NODE}/tasks/{escaped}/log?start=0&limit=50"))
        .await;
    let expected = json!([
        { "n": 1, "t": format!("starting CT 2000102: {shown}") },
        { "n": 2, "t": "unable to stop VM '2000101' - project 4096, vm-102-disk-0, VM 1000000" },
        { "n": 3, "t": "TASK OK" },
    ]);
    assert_eq!(reply.data(), &expected);
    let reply = client.get(&format!("{NODE}/tasks/{real}/status")).await;
    assert_eq!(reply.error(), (400, "Parameter verification failed."));
    assert!(reply.body["errors"]["upid"].is_string());

    client
        .get(&format!("{NODE}/tasks?vmid=2000102&limit=5"))
        .await;
    let asked = fake.requests();
    assert!(asked.iter().any(|one| one.query == "vmid=102&limit=5"));
    let reply = client.get(&format!("{NODE}/tasks?vmid=102")).await;
    assert_eq!(reply.data(), &json!([]));
}

#[tokio::test]
async fn lists_hold_what_the_token_reads() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake, json!({})).await;
    let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.Audit"] }]);
    let client = Client::with(&server, &admin, "one", grants).await;
    let reply = client.get(&format!("{NODE}/lxc")).await;
    let guests = reply.data().as_array().unwrap();
    assert_eq!(guests.len(), 1);
    assert_eq!(guests[0]["vmid"], "1000102");
    for path in ["qemu", "storage", "tasks"] {
        let reply = client.get(&format!("{NODE}/{path}")).await;
        assert_eq!(reply.data(), &json!([]), "{path}");
    }
}

#[tokio::test]
async fn only_the_right_id_exists() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({ "api_prefix": 2 })).await;
    let client = Client::full(&server, &admin).await;
    for id in ["102", "1000102", "999999999"] {
        let reply = client.get(&format!("{NODE}/lxc/{id}/config?{MARK}")).await;
        let text = format!("Configuration file 'nodes/node-a/lxc/{id}.conf' does not exist");
        assert_eq!(reply.error(), (500, &*text));
    }
    let reply = client.get(&format!("{NODE}/lxc/99/config?{MARK}")).await;
    assert_eq!(reply.error(), (400, "Parameter verification failed."));
    assert_eq!(marked(&fake), [""; 0]);
}
