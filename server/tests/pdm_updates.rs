//! The updates of the nodes in the format of PDM.

mod support;

use rookery::gateway::{CALLS, Need, ONE_NODE, Privilege, ROUTES};
use serde_json::{Value, json};
use support::TestServer;
use support::client::{Client, add, until};
use support::fake_pve::FakePve;
use support::pdm::{check, complete};

const NOW: i64 = 1_800_000_000;

#[tokio::test]
async fn summary_of_updates() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut nodes = Vec::new();
    for name in ["node-a", "node-b", "node-c", "node-d", "node-e"] {
        let fake = FakePve::named(name).await;
        complete(&fake, name);
        if name == "node-c" {
            fake.respond("GET", "/nodes/node-c/apt/update", 500, json!("broken"));
        }
        if name == "node-e" {
            // Before 9.2.1, only root may ask.
            let text = json!("Permission check failed (/nodes/node-e, Sys.Modify)");
            fake.respond("GET", "/nodes/node-e/apt/update", 403, text);
        }
        let id = add(&server, &admin, &fake, json!({})).await;
        nodes.push((fake, id));
    }
    let known = |id: i64| {
        let list = server.state.poller.updates();
        list.iter().any(|one| one.node_id == id)
    };
    until(|| [0, 1, 3, 4].iter().all(|at: &usize| known(nodes[*at].1))).await;
    nodes[1].0.stop();
    let failed = |node: &Value| node["view"]["state"] == "off";
    admin.wait_for(nodes[1].1, failed).await;

    let seen = json!([{ "privileges": ["Sys.Audit"] }]);
    let pdm = Client::with(&server, &admin, "all", seen).await.pdm();
    let reply = pdm.get("/remotes/updates/summary").await;
    check("GET /remotes/updates/summary", reply.data());
    let remotes = &reply.data()["remotes"];
    let good = |name: &str| {
        json!({ "remote-type": "pve", "status": "success", "nodes": {
            name: { "number-of-updates": 1, "last-refresh": NOW, "status": "success" },
        } })
    };
    assert_eq!(remotes["node-a"], good("node-a"));
    assert_eq!(remotes["node-d"], good("node-d"));
    let off = json!({ "remote-type": "pve", "status": "error", "nodes": {},
        "status-message": "the node does not answer" });
    assert_eq!(remotes["node-b"], off);
    let never = json!({ "remote-type": "pve", "status": "unknown", "nodes": {} });
    assert_eq!(remotes["node-c"], never);
    let hidden = &remotes["node-e"]["nodes"]["node-e"];
    assert_eq!(
        (&hidden["status"], &hidden["last-refresh"]),
        (&json!("error"), &json!(0))
    );
    assert!(hidden["status-message"].as_str().unwrap().contains("root"));

    let path = "/pve/remotes/node-a/updates";
    let reply = pdm.get(path).await;
    check("GET /pve/remotes/{remote}/updates", reply.data());
    assert_eq!(*reply.data(), good("node-a"));

    // Another token sees one node only, and one that sees guests sees none.
    let one = json!([{ "node_id": nodes[0].1, "privileges": ["Sys.Audit"] }]);
    let pdm = Client::with(&server, &admin, "one", one).await.pdm();
    let reply = pdm.get("/remotes/updates/summary").await;
    let names: Vec<_> = reply.data()["remotes"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(names, ["node-a"]);
    assert_eq!(pdm.get("/pve/remotes/node-d/updates").await.status, 403);
    let guests = json!([{ "privileges": ["VM.Audit"] }]);
    let pdm = Client::with(&server, &admin, "guests", guests).await.pdm();
    let reply = pdm.get("/remotes/updates/summary").await;
    assert_eq!(*reply.data(), json!({ "remotes": {} }));
    assert_eq!(pdm.get(path).await.status, 403);
}

#[tokio::test]
async fn what_needs_root_is_not_served() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let fake = FakePve::start().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let pdm = client.pdm();
    let node = "/pve/remotes/node-a/nodes/node-a/apt";
    for path in ["changelog?name=bash", "update-changelogs"] {
        assert_eq!(
            pdm.get(&format!("{node}/{path}")).await.status,
            501,
            "{path}"
        );
        assert_eq!(
            client
                .get(&format!("/nodes/node-a/apt/{path}"))
                .await
                .status,
            501
        );
    }
    assert_eq!(pdm.post(&format!("{node}/update"), &[]).await.status, 501);
    assert_eq!(
        client.post("/nodes/node-a/apt/update", &[]).await.status,
        501
    );
    assert_eq!(pdm.post("/remotes/updates/refresh", &[]).await.status, 501);
}

#[tokio::test]
async fn read_routes_need_their_privilege() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let fake = FakePve::start().await;
    complete(&fake, "node-a");
    add(&server, &admin, &fake, json!({})).await;
    let mut tried = 0;
    for route in ROUTES.iter().filter(|one| one.method == "GET") {
        let Some(path) = route.call else { continue };
        let mut core = ONE_NODE.iter().chain(CALLS);
        let call = core.find(|call| call.method == "GET" && call.path == path);
        // The others leave out of the answer what the token cannot see.
        let (Need::Node(all) | Need::Guest(all)) = call.unwrap().need else {
            continue;
        };
        let vmid = if path.contains("/lxc") { "102" } else { "101" };
        let path = route.path.replace("{vmid}", vmid);
        let mut path = path.replace("{node}", "node-a");
        for remote in ["{remote}", "{id}"] {
            path = path.replace(remote, "node-a");
        }
        let query = match path.rsplit('/').next().unwrap() {
            "rrddata" => "?timeframe=hour&cf=AVERAGE",
            "transaction-changelogs" | "termlog" => "?start-time=1799000000",
            "installed-changelog" => "?name=bash",
            _ => "",
        };
        path.push_str(query);
        let open = |one: &&Privilege| one.is_open();
        let needed: Vec<_> = all.iter().filter(open).collect();
        let others = Privilege::ALL.iter().filter(open);
        let others: Vec<_> = others.filter(|one| !all.contains(one)).collect();
        for (privileges, status) in [(json!(others), 403), (json!(needed), 200)] {
            let name = format!("t{tried}-{status}");
            let grants = json!([{ "privileges": privileges }]);
            let client = Client::with(&server, &admin, &name, grants).await;
            let reply = client.pdm().get(&path).await;
            assert_eq!(reply.status, status, "{path}: {}", reply.text);
        }
        tried += 1;
    }
    assert!(tried >= 20, "{tried}");
}
