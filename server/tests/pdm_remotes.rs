//! Remotes, nodes, resources and tasks in the format of PDM.

mod support;

use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Value, json};
use support::client::{Client, Reply, add};
use support::fake_pve::{FakePve, SECRET};
use support::pdm::{check, complete};
use support::{Admin, TestServer};

const FORM: &str = "/pve/remotes/{remote}";
const TASK: &str = "UPID:node-a:0000000A:00000001:6B49D200:vzstart:102:user@pve!panel:";

struct Two {
    a: FakePve,
    b: FakePve,
    ids: [i64; 2],
}

async fn two(server: &TestServer, admin: &Admin<'_>) -> Two {
    let (a, b) = tokio::join!(FakePve::start(), FakePve::named("node-b"));
    complete(&a, "node-a");
    complete(&b, "node-b");
    let ids = [
        add(server, admin, &a, json!({})).await,
        add(server, admin, &b, json!({})).await,
    ];
    Two { a, b, ids }
}

fn names(reply: &Reply, field: &str) -> Vec<String> {
    let list = reply.data().as_array().unwrap().iter();
    list.map(|one| one[field].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn each_node_is_a_remote() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let reply = pdm.get("/pve/remotes").await;
    check("GET /pve/remotes", reply.data());
    assert_eq!(names(&reply, "remote"), ["node-a", "node-b"]);

    let reply = pdm.get("/remotes/remote").await;
    check("GET /remotes/remote", reply.data());
    let endpoint = two.a.endpoint();
    let node = format!(
        "hostname={}:{},fingerprint={}",
        endpoint.host,
        endpoint.port,
        two.a.fingerprint()
    );
    let wanted = json!({
        "id": "node-a", "type": "pve", "nodes": [node], "token": "",
        "authid": FakePve::token().id,
    });
    assert_eq!(reply.data()[0], wanted);
    assert!(!reply.text.contains(SECRET));
    let reply = pdm.get("/remotes/remote/node-a/config").await;
    check("GET /remotes/remote/{id}/config", reply.data());
    assert_eq!(*reply.data(), wanted);
    let reply = pdm.get("/remotes/remote/node-b/version").await;
    check("GET /remotes/remote/{id}/version", reply.data());
    assert_eq!(reply.data()["version"], "9.1.2");
    let reply = pdm.get("/remotes/remote/node-z/config").await;
    assert_eq!(reply.plain(), (404, "no such remote 'node-z'"));
}

#[tokio::test]
async fn remotes_need_a_permission_there() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let grants = json!([{ "node_id": two.ids[1], "vmid": 102, "privileges": ["VM.Audit"] }]);
    let guest = Client::with(&server, &admin, "guest", grants).await.pdm();
    assert_eq!(
        names(&guest.get("/pve/remotes").await, "remote"),
        ["node-b"]
    );
    // Address, fingerprint and user are of the node.
    assert_eq!(*guest.get("/remotes/remote").await.data(), json!([]));
    let reply = guest.get("/resources/list").await;
    let list = reply.data();
    assert_eq!(names(&reply, "remote"), ["node-b"]);
    let resources = list[0]["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0]["id"], "remote/node-b/guest/102");
    let refused = (403, "permission check failed");
    for path in [
        "/remotes/remote/node-b/config",
        "/remotes/remote/node-b/version",
        "/pve/remotes/node-a/resources",
        "/pve/remotes/node-a/nodes",
        "/pve/remotes/node-a/tasks",
        "/pve/remotes/node-b/cluster-nextid",
        "/pve/remotes/node-b/cluster-status",
        "/pve/remotes/node-b/nodes/node-b/status",
        "/pve/remotes/node-z/nodes",
    ] {
        assert_eq!(guest.get(path).await.plain(), refused, "{path}");
    }
}

#[tokio::test]
async fn long_name_is_left_out() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let fake = FakePve::start().await;
    let long = "a".repeat(33);
    add(&server, &admin, &fake, json!({ "api_name": long })).await;
    let client = Client::full(&server, &admin).await;
    assert_eq!(*client.pdm().get("/pve/remotes").await.data(), json!([]));
    assert_eq!(*client.pdm().get("/resources/list").await.data(), json!([]));
    let path = format!("/pve/remotes/{long}/lxc");
    assert_eq!(client.pdm().get(&path).await.status, 404);
    assert_eq!(client.get("/nodes").await.data()[0]["node"], json!(long));
}

#[tokio::test]
async fn name_in_the_api_is_the_remote() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let fake = FakePve::start().await;
    complete(&fake, "node-a");
    add(&server, &admin, &fake, json!({ "api_name": "attic" })).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let reply = pdm.get("/pve/remotes/attic/nodes").await;
    assert_eq!(names(&reply, "node"), ["node-a"]);
    let reply = pdm.get("/pve/remotes/attic/nodes/node-a/status").await;
    assert_eq!(reply.data()["cpuinfo"]["cpus"], 8);
    let reply = pdm.get("/pve/remotes/attic/nodes/attic/status").await;
    assert_eq!(reply.status, 400);
    let reply = pdm.get("/resources/list").await;
    let mut list = reply.data()[0]["resources"].as_array().unwrap().iter();
    assert!(list.any(|one| one["id"] == "remote/attic/node/node-a"));
}

#[tokio::test]
async fn resources_are_grouped() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let _two = two(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let reply = pdm.get("/resources/list?max-age=0").await;
    check("GET /resources/list", reply.data());
    assert_eq!(names(&reply, "remote"), ["node-a", "node-b"]);
    let resources = |reply: &Reply, at: usize| -> Vec<(String, String)> {
        let list = reply.data()[at]["resources"].as_array().unwrap().iter();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        list.map(|one| (text(&one["type"]), text(&one["id"])))
            .collect()
    };
    let wanted = [
        ("pve-qemu", "remote/node-b/guest/101"),
        ("pve-lxc", "remote/node-b/guest/102"),
        ("pve-node", "remote/node-b/node/node-b"),
        ("pve-storage", "remote/node-b/storage/node-b/local"),
    ];
    let wanted = wanted.map(|(kind, id)| (kind.to_owned(), id.to_owned()));
    assert_eq!(resources(&reply, 1), wanted);
    let guest = &reply.data()[0]["resources"][1];
    assert_eq!(guest["tags"], json!(["tag-1", "tag-2"]));
    assert_eq!(
        (&guest["template"], &guest["pool"]),
        (&json!(false), &json!(""))
    );

    let reply = pdm.get("/resources/list?resource-type=lxc").await;
    for at in 0..2 {
        assert_eq!(resources(&reply, at).len(), 1);
        assert_eq!(resources(&reply, at)[0].0, "pve-lxc");
    }
    for wrong in ["view=x", "resource-type=x", "max-age=x"] {
        let reply = pdm.get(&format!("/resources/list?{wrong}")).await;
        assert_eq!(reply.status, 400, "{wrong}");
    }

    let reply = pdm.get("/pve/remotes/node-a/resources?kind=vm").await;
    check(&format!("GET {FORM}/resources"), reply.data());
    assert_eq!(names(&reply, "type"), ["qemu", "lxc"]);
    let reply = pdm.get("/pve/remotes/node-a/resources").await;
    assert_eq!(names(&reply, "type"), ["qemu", "lxc", "node", "storage"]);
}

#[tokio::test]
async fn folders_are_the_groups() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (a, b, c) = tokio::join!(
        FakePve::start(),
        FakePve::named("node-b"),
        FakePve::named("node-c")
    );
    let mut ids = Vec::new();
    for (fake, name, group) in [
        (&a, "node-a", "home"),
        (&b, "node-b", "attic"),
        (&c, "node-c", ""),
    ] {
        complete(fake, name);
        ids.push(add(&server, &admin, fake, json!({ "group": group })).await);
    }
    let client = Client::full(&server, &admin).await;
    let pdm = client.pdm();
    let reply = pdm.get("/config/folders").await;
    check("GET /config/folders", reply.data());
    assert_eq!(names(&reply, "folder"), ["attic", "home"]);
    let reply = pdm.get("/remotes/remote").await;
    check("GET /remotes/remote", reply.data());
    assert_eq!(reply.data()[0]["folder"], "home");
    assert_eq!(reply.data()[2].get("folder"), None);
    for (path, field) in [("/remotes/remote", "id"), ("/resources/list", "remote")] {
        let reply = pdm.get(&format!("{path}?folder=attic")).await;
        assert_eq!(names(&reply, field), ["node-b"]);
    }

    let grants = json!([{ "node_id": ids[0], "vmid": 102, "privileges": ["VM.Audit"] }]);
    let guest = Client::with(&server, &admin, "guest", grants).await.pdm();
    assert_eq!(
        names(&guest.get("/config/folders").await, "folder"),
        ["home"]
    );
    for path in ["/remotes/remote", "/resources/list"] {
        for folder in ["attic", "nothing"] {
            let reply = guest.get(&format!("{path}?folder={folder}")).await;
            let text = format!("no such folder '{folder}'");
            assert_eq!(reply.plain(), (404, text.as_str()), "{path}");
        }
    }
    for method in [Method::POST, Method::PUT, Method::DELETE] {
        let reply = pdm
            .json(method, "/config/folders", json!({ "folder": "new" }))
            .await;
        assert_eq!(reply.status, 501);
    }

    // PDM does not take every name that a group can have.
    let mut input = support::node_input(&c);
    input["group"] = json!("Living room");
    let path = format!("/api/nodes/{}", ids[2]);
    assert_eq!(admin.send(Method::PUT, &path, input).await.0, 200);
    assert_eq!(
        names(&pdm.get("/config/folders").await, "folder"),
        ["attic", "home"]
    );
    assert_eq!(
        pdm.get("/remotes/remote").await.data()[2].get("folder"),
        None
    );
}

#[tokio::test]
async fn search_shows_only_what_the_token_sees() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let mut input = support::node_input(&two.b);
    input["group"] = json!("attic");
    let path = format!("/api/nodes/{}", two.ids[1]);
    assert_eq!(admin.send(Method::PUT, &path, input).await.0, 200);
    let pdm = Client::full(&server, &admin).await.pdm();
    let grants = json!([{ "node_id": two.ids[1], "vmid": 102, "privileges": ["VM.Audit"] }]);
    let guest = Client::with(&server, &admin, "guest", grants).await.pdm();
    let both = ["node-a/guest/102", "node-b/guest/102"];
    assert_eq!(found(&pdm, "type:lxc").await, both);
    for text in [
        "%2Btype:lxc%20%2Bremote:node-b",
        "%2Btype:lxc%20folder:attic",
    ] {
        assert_eq!(found(&pdm, text).await, both[1..]);
    }
    assert_eq!(found(&pdm, "type:remote").await, ["node-a", "node-b"]);
    assert_eq!(found(&guest, "type:lxc").await, both[1..]);
    assert!(found(&guest, "type:qemu").await.is_empty());
    for wrong in [
        "view:x",
        "folder:attic%20folder:b",
        "folder:attic&folder=attic",
    ] {
        let reply = pdm.get(&format!("/resources/list?search={wrong}")).await;
        assert_eq!(reply.status, 400, "{wrong}");
        assert!(reply.text.contains("'search'"), "{}", reply.text);
    }
    let reply = guest.get("/resources/list?search=folder:home").await;
    assert_eq!(reply.plain(), (404, "no such folder 'home'"));

    two.a.stop();
    assert_eq!(found(&pdm, "type:lxc").await, ["node-a off", both[1]]);
    assert_eq!(
        found(&pdm, "%2Btype:lxc%20%2Bremote:node-b").await,
        both[1..]
    );
}

/// The IDs of the resources. A remote without them has its name.
async fn found(client: &Client<'_>, search: &str) -> Vec<String> {
    let path = format!("/resources/list?search={search}");
    let reply = client.get(&path).await;
    check("GET /resources/list", reply.data());
    let mut ids = Vec::new();
    for remote in reply.data().as_array().unwrap() {
        let name = remote["remote"].as_str().unwrap();
        let Some(list) = remote["resources"].as_array() else {
            ids.push(format!("{name} off"));
            continue;
        };
        if list.is_empty() {
            ids.push(name.to_owned());
        }
        let list = list.iter().map(|one| one["id"].as_str().unwrap());
        ids.extend(list.map(|id| id.replace("remote/", "")));
    }
    ids
}

#[tokio::test]
async fn node_that_is_off_is_an_error() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    two.b.stop();
    let reply = pdm.get("/resources/list").await;
    check("GET /resources/list", reply.data());
    let list = reply.data();
    assert_eq!(list[0]["resources"].as_array().unwrap().len(), 4);
    assert_eq!(list[0].get("error"), None);
    let off = json!({ "remote": "node-b", "error": "the node does not answer" });
    assert_eq!(list[1], off);
    let text = "the node does not answer";
    let reply = pdm.get("/pve/remotes/node-b/resources").await;
    assert_eq!(reply.plain(), (400, text));
    let reply = pdm.get("/pve/remotes/node-b/nodes").await;
    assert_eq!(reply.plain(), (400, text));
    // Its name and address are still known.
    assert_eq!(names(&pdm.get("/remotes/remote").await, "id").len(), 2);
}

#[tokio::test]
async fn free_id_of_each_node() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    two.b.respond("GET", "/cluster/nextid", 200, json!("100"));
    let client = Client::full(&server, &admin).await;
    for (name, id) in [("node-a", 103), ("node-b", 100)] {
        let path = format!("/pve/remotes/{name}/cluster-nextid");
        assert_eq!(*client.pdm().get(&path).await.data(), json!(id));
    }
    // The other format cannot say for which node.
    assert_eq!(client.get("/cluster/nextid").await.status, 501);
}

#[tokio::test]
async fn nodes_have_the_fields_of_pdm() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let _two = two(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    for path in [
        "/cluster-status",
        "/nodes",
        "/nodes/{node}/status",
        "/nodes/{node}/rrddata?timeframe=hour&cf=AVERAGE",
        "/nodes/{node}/storage?content=iso&content=vztmpl",
        "/nodes/{node}/apt/update",
        "/nodes/{node}/apt/history?limit=5&package=bash&since=1&until=2",
        "/nodes/{node}/apt/transaction-changelogs?start-time=1799000000&start-index=0",
        "/nodes/{node}/apt/installed-changelog?name=bash&since-version=1&to-version=2",
        "/nodes/{node}/apt/termlog?start-time=1799000000&format=plain",
        "/nodes/{node}/apt/repositories",
        "/tasks",
    ] {
        let real = path.replace("{node}", "node-b");
        let reply = pdm.get(&format!("/pve/remotes/node-b{real}")).await;
        let form = path.split('?').next().unwrap();
        check(&format!("GET {FORM}{form}"), reply.data());
        let empty = reply.data().as_array().is_some_and(Vec::is_empty);
        assert!(!empty, "{path}");
    }
    let path = "/pve/remotes/node-a/nodes/node-a/rrddata?timeframe=hour&cf=AVERAGE";
    let reply = pdm.get(path).await;
    let point = &reply.data()[0];
    for name in ["cpu-current", "cpu-max", "mem-used", "mem-total", "net-in"] {
        assert!(point[name].is_number(), "{name} in {point}");
    }
}

#[tokio::test]
async fn tasks_of_a_remote() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let path = format!("/nodes/node-a/tasks/{TASK}");
    let status = |status: &str| {
        json!({
            "id": "102", "node": "node-a", "pid": 10, "pstart": 1, "starttime": 1_800_000_000,
            "status": status, "type": "vzstart", "upid": TASK, "user": "user@pve",
            "tokenid": "panel",
        })
    };
    let answer = |data| {
        two.a
            .respond("GET", &format!("{path}/status"), 200, status(data));
    };
    answer("running");
    let log = json!([{ "n": 1, "t": "starting CT 102" }]);
    two.a.respond("GET", &format!("{path}/log"), 200, log);
    let base = format!("/pve/remotes/node-a/tasks/pve:node-a!{TASK}");
    let reply = pdm.get(&format!("{base}/status")).await;
    check(&format!("GET {FORM}/tasks/{{upid}}/status"), reply.data());
    assert_eq!(reply.data()["upid"], TASK);
    // PDM also reads its older form, without the type.
    let old = base.replace("pve:", "");
    assert_eq!(pdm.get(&format!("{old}/status")).await.status, 200);
    let reply = pdm.get(&format!("{base}/log?limit=5")).await;
    check(&format!("GET {FORM}/tasks/{{upid}}/log"), reply.data());
    assert_eq!(reply.data()[0]["t"], "starting CT 102");

    // It waits for the end, if asked.
    let start = Instant::now();
    let waiting = format!("{base}/status?wait=true");
    let end = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        answer("stopped");
    };
    let (reply, ()) = tokio::join!(pdm.get(&waiting), end);
    assert_eq!(reply.data()["status"], "stopped");
    assert!(start.elapsed() >= Duration::from_millis(300));

    two.a.forget_requests();
    let other = TASK.replace("node-a", "node-b");
    for bad in [
        format!("node-b!{TASK}"),
        format!("node-b!{other}"),
        format!("node-a!{other}"),
        TASK.to_owned(),
        format!("pbs:node-a!{TASK}"),
        format!("pve:node-b!{TASK}"),
        "node-a!UPID:node-a:x".to_owned(),
    ] {
        let reply = pdm
            .get(&format!("/pve/remotes/node-a/tasks/{bad}/status"))
            .await;
        assert_eq!(reply.status, 400, "{bad}");
    }
    let asked = two.a.requests().into_iter();
    let asked: Vec<_> = asked.filter(|one| one.path.contains("/tasks/")).collect();
    assert_eq!(asked.len(), 0, "{:?}", asked.first().map(|one| &one.path));
}

#[tokio::test]
async fn own_task_needs_no_audit() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let real = "/nodes/node-a/lxc/102/status/start";
    two.a.respond("POST", real, 200, json!(TASK));
    let status = json!({
        "id": "102", "node": "node-a", "pid": 10, "pstart": 1, "starttime": 1_800_000_000,
        "status": "stopped", "exitstatus": "OK", "type": "vzstart", "upid": TASK,
        "user": "user@pve",
    });
    let path = format!("/nodes/node-a/tasks/{TASK}/status");
    two.a.respond("GET", &path, 200, status);
    let grants = json!([
        { "node_id": two.ids[0], "vmid": 102, "privileges": ["VM.PowerMgmt"] },
    ]);
    let pdm = Client::with(&server, &admin, "power", grants).await.pdm();
    let remote = "/pve/remotes/node-a";
    let task = format!("{remote}/tasks/node-a!{TASK}/status");
    let refused = (403, "permission check failed");
    assert_eq!(pdm.get(&task).await.plain(), refused);
    let reply = pdm.post(&format!("{remote}/lxc/102/start"), &[]).await;
    assert_eq!(*reply.data(), format!("pve:node-a!{TASK}"));
    assert_eq!(pdm.get(&task).await.data()["exitstatus"], "OK");
}

#[tokio::test]
async fn node_shuts_down() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let grants = json!([{ "node_id": two.ids[1], "privileges": ["Sys.PowerMgmt"] }]);
    let pdm = Client::with(&server, &admin, "power", grants).await.pdm();
    let path = "/pve/remotes/node-b/nodes/node-b/status";
    let reply = pdm.json(Method::POST, path, json!({})).await;
    assert_eq!(reply.status, 400);
    let body = json!({ "command": "shutdown" });
    let reply = pdm.json(Method::POST, path, body.clone()).await;
    assert_eq!(*reply.data(), Value::Null);
    let path = "/pve/remotes/node-a/nodes/node-a/status";
    assert_eq!(pdm.json(Method::POST, path, body).await.status, 403);
    // As when someone does it from the pages, so it will be no alarm.
    admin
        .wait_for(two.ids[1], |node| node["view"]["state"] == "stopping")
        .await;
}

#[tokio::test]
async fn permissions_are_translated() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let two = two(&server, &admin).await;
    let get = async |name: &str, grants: Value| {
        let client = Client::with(&server, &admin, name, grants).await;
        client.pdm().get("/access/permissions").await.data().clone()
    };
    let grants = json!([{ "node_id": two.ids[0], "vmid": 102, "privileges": ["VM.Audit"] }]);
    let wanted = json!({ "/resource/node-a/guest/102": { "Resource.Audit": true } });
    assert_eq!(get("guest", grants).await, wanted);

    let node = json!([{ "node_id": two.ids[0], "privileges": ["Sys.Audit", "Sys.PowerMgmt"] }]);
    let held = json!({ "Resource.Audit": true, "Sys.PowerManagement": true });
    let wanted = json!({ "/resource/node-a/node/node-a": held });
    assert_eq!(get("node", node).await, wanted);

    // One option is not the whole configuration.
    let one = json!([{ "node_id": two.ids[0], "privileges": ["VM.Config.CPU"] }]);
    assert_eq!(get("cpu", one).await, json!({}));

    let all = Client::full(&server, &admin).await.pdm();
    let reply = all.get("/access/permissions").await;
    for path in ["/resource/node-a", "/resource/node-b"] {
        assert_eq!(reply.data()[path]["Resource.Audit"], true, "{path}");
    }
    let guest = json!({
        "Resource.Audit": true, "Resource.Manage": true, "Resource.Modify": true,
        "Resource.PowerManagement": true,
    });
    assert_eq!(reply.data()["/resource/node-b/guest/101"], guest);
}
