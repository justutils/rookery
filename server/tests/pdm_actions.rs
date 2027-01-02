//! Guests in the format of PDM: what changes something.

mod support;

use reqwest::Method;
use rookery::gateway::{CALLS, Privilege, ROUTES};
use serde_json::{Value, json};
use support::client::{Client, add};
use support::fake_pve::FakePve;
use support::pdm::{check, complete};
use support::{Admin, TestServer};

const REMOTE: &str = "/pve/remotes/node-a";
/// Each action, its address on the node and the type of its task.
const ACTIONS: &[(&str, &str, &str, &str)] = &[
    ("POST", "start", "status/start", "start"),
    ("POST", "shutdown", "status/shutdown", "shutdown"),
    ("POST", "stop", "status/stop", "stop"),
    ("POST", "reboot", "status/reboot", "reboot"),
    ("POST", "snapshot", "snapshot", "snapshot"),
    (
        "DELETE",
        "snapshot/{snapname}",
        "snapshot/before",
        "delsnapshot",
    ),
    (
        "POST",
        "snapshot/{snapname}/rollback",
        "snapshot/before/rollback",
        "rollback",
    ),
];

/// Those that only a VM has.
const ONLY_VM: &[(&str, &str, &str, &str)] = &[
    ("POST", "reset", "status/reset", "reset"),
    ("POST", "suspend", "status/suspend", "suspend"),
    ("POST", "resume", "status/resume", "resume"),
];

fn of_kind(
    kind: &str,
) -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str, &'static str)> {
    ACTIONS
        .iter()
        .chain(if kind == "qemu" { ONLY_VM } else { &[] })
}

fn upid(kind: &str, vmid: u32) -> String {
    format!("UPID:node-a:0000000A:00000001:6B49D200:{kind}:{vmid}:user@pve!panel:")
}

/// A node that says yes to everything, with tasks that end at once unless they stay.
async fn one(server: &TestServer, admin: &Admin<'_>, stays: bool) -> (FakePve, i64) {
    let fake = FakePve::start().await;
    complete(&fake, "node-a");
    for (kind, vmid, short) in [("lxc", 102, "vz"), ("qemu", 101, "qm")] {
        let real = format!("/nodes/node-a/{kind}/{vmid}");
        for (method, _, path, task) in of_kind(kind) {
            let upid = upid(&format!("{short}{task}"), vmid);
            fake.respond(method, &format!("{real}/{path}"), 200, json!(upid));
            let status = if stays {
                json!({ "status": "running" })
            } else {
                json!({ "status": "stopped", "exitstatus": "OK" })
            };
            let path = format!("/nodes/node-a/tasks/{upid}/status");
            fake.respond("GET", &path, 200, status);
        }
        fake.respond("PUT", &format!("{real}/config"), 200, Value::Null);
    }
    let id = add(server, admin, &fake, json!({})).await;
    (fake, id)
}

/// What changes something on the node.
fn sent(fake: &FakePve) -> Vec<String> {
    let all = fake.requests().into_iter();
    all.filter(|one| one.method != "GET")
        .map(|one| format!("{} {} {}{}", one.method, one.path, one.query, one.body))
        .collect()
}

fn running(server: &TestServer) -> bool {
    let jobs = json!(server.state.jobs.snapshot());
    let mut jobs = jobs.as_array().unwrap().iter();
    jobs.any(|job| job["step"] != "done")
}

async fn idle(server: &TestServer) {
    support::client::until(|| !running(server)).await;
}

#[tokio::test]
async fn actions_give_the_task_of_the_remote() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin, false).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    for (kind, vmid, short) in [("lxc", 102, "vz"), ("qemu", 101, "qm")] {
        for (method, form, real, task) in of_kind(kind) {
            idle(&server).await;
            fake.forget_requests();
            let path = form.replace("{snapname}", "before");
            let path = format!("{REMOTE}/{kind}/{vmid}/{path}");
            let (more, body): (&[_], _) = if *form == "snapshot" {
                (&[("snapname", "before")], "snapname=before")
            } else {
                (&[], "")
            };
            let reply = pdm.send(method.parse().unwrap(), &path, more).await;
            let route = format!("{method} /pve/remotes/{{remote}}/{kind}/{{vmid}}/{form}");
            check(&route, reply.data());
            let upid = upid(&format!("{short}{task}"), vmid);
            assert_eq!(*reply.data(), format!("pve:node-a!{upid}"));
            let wanted = format!("{method} /nodes/node-a/{kind}/{vmid}/{real} {body}");
            assert_eq!(sent(&fake), [wanted]);
        }
    }
}

#[tokio::test]
async fn both_formats_are_one_action() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin, true).await;
    let client = Client::full(&server, &admin).await;
    let pdm = client.pdm();
    let body = json!({ "snapname": "before", "description": "a" });
    let path = format!("{REMOTE}/lxc/102/snapshot");
    pdm.json(Method::POST, &path, body).await.data();
    fake.forget_requests();
    let reply = client
        .post("/nodes/node-a/lxc/1000102/status/stop", &[])
        .await;
    assert_eq!(reply.error(), (500, "CT is locked (snapshot)"));
    let reply = pdm.post(&format!("{REMOTE}/lxc/102/stop"), &[]).await;
    let text = "api error (status = 500: CT is locked (snapshot))";
    assert_eq!(reply.plain(), (400, text));
    assert_eq!(sent(&fake), Vec::<String>::new());
    // Then the other way round.
    client
        .post("/nodes/node-a/qemu/1000101/status/start", &[])
        .await
        .data();
    let reply = pdm.post(&format!("{REMOTE}/qemu/101/reboot"), &[]).await;
    assert_eq!(reply.status, 400);
    assert!(reply.text.contains("can't lock file"), "{}", reply.text);
    let jobs = json!(server.state.jobs.snapshot());
    assert_eq!(jobs.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn privileges_are_the_same() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (_fake, _) = one(&server, &admin, false).await;
    let mut tried = 0;
    let mut routes: Vec<_> = ROUTES.iter().filter(|one| one.method != "GET").collect();
    // These have a permission for each guest of their list, and tests of their own.
    routes.retain(|route| !route.path.contains("/bulk-action/"));
    // After this one the node is on its way down.
    routes.sort_by_key(|route| route.path.contains("{node}"));
    for route in routes {
        let core = route.call.unwrap();
        let mut calls = CALLS.iter();
        let call = calls.find(|call| call.method == route.method && call.path == core);
        let all = call.unwrap().need.privileges();
        let vmid = if route.path.contains("/lxc/") {
            "102"
        } else {
            "101"
        };
        let path = route.path.replace("{remote}", "node-a");
        let path = path.replace("{node}", "node-a").replace("{vmid}", vmid);
        let path = path.replace("{snapname}", "before");
        let body = if route.path.ends_with("/config") {
            json!({ "description": "x" })
        } else if route.path.ends_with("/snapshot") {
            json!({ "snapname": "before" })
        } else if route.path.contains("{node}") {
            json!({ "command": "reboot" })
        } else {
            json!({})
        };
        let open = |one: &&Privilege| one.is_open();
        let others = Privilege::ALL.iter().filter(open);
        let others: Vec<_> = others.filter(|one| !all.contains(one)).collect();
        let needed: Vec<_> = all.iter().filter(open).collect();
        // The rollback leaves this guest as it is, or needs the privilege for the power too.
        let power = route.path.ends_with("/rollback").then_some("VM.PowerMgmt");
        for (privileges, status) in [(json!(others), 403), (json!(needed), 200)] {
            let name = format!("t{tried}-{status}");
            let mut grants = vec![json!({ "privileges": privileges })];
            if status == 200 {
                grants[0]["privileges"]
                    .as_array_mut()
                    .unwrap()
                    .extend(power.map(|one| json!(one)));
            }
            let client = Client::with(&server, &admin, &name, json!(grants)).await;
            idle(&server).await;
            let reply = client
                .pdm()
                .json(route.method.clone(), &path, body.clone())
                .await;
            assert_eq!(reply.status, status, "{path}: {}", reply.text);
        }
        tried += 1;
    }
    assert!(tried >= 19, "{tried}");
}

#[tokio::test]
async fn options_of_the_configuration() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin, false).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let path = format!("{REMOTE}/lxc/102/config");
    fake.forget_requests();
    let body = json!({ "cores": 2, "onboot": true, "tags": ["a", "b"], "delete": ["description"] });
    let reply = pdm.json(Method::PUT, &path, body).await;
    assert_eq!(*reply.data(), Value::Null);
    let sent = sent(&fake);
    let (start, form) = sent[0].rsplit_once(' ').unwrap();
    assert_eq!(start, "PUT /nodes/node-a/lxc/102/config");
    let mut form: Vec<_> = form.split('&').collect();
    form.sort_unstable();
    assert_eq!(
        form,
        ["cores=2", "delete=description", "onboot=1", "tags=a%3Bb"]
    );

    fake.forget_requests();
    for body in [
        json!({ "net0": "name=eth0" }),
        json!({ "cores": "many" }),
        json!({ "onboot": "maybe" }),
        json!({ "delete": ["net0"] }),
        json!({ "cores": 2, "node": "node-b" }),
    ] {
        let reply = pdm.json(Method::PUT, &path, body.clone()).await;
        assert_eq!(reply.status, 400, "{body}");
    }
    assert!(nothing_sent(&fake));
}

fn nothing_sent(fake: &FakePve) -> bool {
    sent(fake).is_empty()
}

#[tokio::test]
async fn false_does_not_start() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin, false).await;
    let status = json!({ "vmid": 102, "status": "stopped" });
    fake.respond("GET", "/nodes/node-a/lxc/102/status/current", 200, status);
    let grants = json!([{ "privileges": ["VM.Snapshot"] }]);
    let client = Client::with(&server, &admin, "snapshots", grants).await;
    let path = format!("{REMOTE}/lxc/102/snapshot/before/rollback");
    let reply = client
        .pdm()
        .json(Method::POST, &path, json!({ "start": true }))
        .await;
    assert_eq!(reply.plain(), (403, "permission check failed"));
    let reply = client
        .pdm()
        .json(Method::POST, &path, json!({ "start": false }))
        .await;
    assert_eq!(
        *reply.data(),
        format!("pve:node-a!{}", upid("vzrollback", 102))
    );
}

#[tokio::test]
async fn broken_connection_is_no_success() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin, false).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let slow = std::time::Duration::from_secs(60);
    let real = "/nodes/node-a/lxc/102/status/start";
    fake.respond_after(slow, "POST", real, 200, json!("late"));
    fake.forget_requests();
    let path = format!("{REMOTE}/lxc/102/start");
    let cut = async {
        for _ in 0..500 {
            if !nothing_sent(&fake) {
                fake.stop();
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    let (reply, ()) = tokio::join!(pdm.post(&path, &[]), cut);
    let (status, text) = reply.plain();
    assert_eq!(status, 400);
    assert!(text.contains("may have done it"), "{text}");
    assert_eq!(sent(&fake).len(), 1);
    // The page of the tokens tells it from a refusal by this number.
    let (_, body) = admin.get("/api/tokens/actions").await;
    assert_eq!(body[0]["status"], 596);
}

#[tokio::test]
async fn change_is_recorded_once() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (_fake, id) = one(&server, &admin, false).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    pdm.post(&format!("{REMOTE}/lxc/102/start"), &[])
        .await
        .data();
    pdm.post(&format!("{REMOTE}/lxc/102/start?x=1"), &[]).await;
    let (_, body) = admin.get("/api/tokens/actions").await;
    let list = body.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let good = &list[1];
    assert_eq!(good["call"], "/nodes/{node}/lxc/{vmid}/status/start");
    assert_eq!(good["method"], "POST");
    assert_eq!((&good["node_id"], &good["vmid"]), (&json!(id), &json!(102)));
    assert_eq!(
        (&good["status"], &good["guest"]),
        (&json!(200), &json!("guest-102"))
    );
    assert_eq!(good["upid"], upid("vzstart", 102));
    assert_eq!(list[0]["status"], 400);
    assert!(list[0]["message"].as_str().unwrap().contains("'x'"));
}

/// The page promises the names of the parameters and not their values.
#[tokio::test]
async fn record_holds_no_values() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin, false).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let start = format!("{REMOTE}/lxc/102/start");
    let reply = pdm.post(&start, &[("node", "value-1")]).await;
    assert!(reply.plain().1.contains("value-1"));
    let long = "x".repeat(20_000);
    let reply = pdm.post(&start, &[("node", &long)]).await;
    assert_eq!(reply.status, 400);
    let refusal = json!({
        "message": "Parameter verification failed.",
        "errors": { "description": "value-2 is wrong" },
    });
    fake.respond("PUT", "/nodes/node-a/lxc/102/config", 400, refusal);
    let config = format!("{REMOTE}/lxc/102/config");
    let reply = pdm
        .send(Method::PUT, &config, &[("description", "value-2")])
        .await;
    assert!(reply.plain().1.contains("value-2"));
    let long = json!("y".repeat(2_000));
    fake.respond("PUT", "/nodes/node-a/lxc/102/config", 400, long);
    pdm.send(Method::PUT, &config, &[("description", "text")])
        .await;

    let (_, body) = admin.get("/api/tokens/actions").await;
    let list = body.as_array().unwrap();
    assert_eq!(list.len(), 4);
    for entry in list {
        let message = entry["message"].as_str().unwrap();
        assert!(!message.is_empty());
        assert!(!message.contains("value-"), "{message}");
        assert!(message.chars().count() <= 500, "{}", message.len());
    }
}

const BULK: &str = "/pve/remotes/node-a/bulk-action/guest";

fn bulk(fake: &FakePve, name: &str) -> String {
    let upid = format!("UPID:node-a:0000000A:00000001:6B49D200:bulk{name}::user@pve!panel:");
    let path = format!("/cluster/bulk-action/guest/{name}");
    fake.respond("POST", &path, 200, json!(upid));
    let status = json!({ "status": "stopped", "exitstatus": "OK" });
    fake.respond(
        "GET",
        &format!("/nodes/node-a/tasks/{upid}/status"),
        200,
        status,
    );
    upid
}

#[tokio::test]
async fn many_guests_are_one_task() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin, false).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    for (name, real, body, form) in [
        (
            "start",
            "start",
            json!({ "vms": [101, 102] }),
            "vms=101&vms=102",
        ),
        (
            "shutdown",
            "shutdown",
            json!({ "vms": [101, 102], "force-stop": false, "timeout": 60, "max-workers": 2 }),
            "vms=101&vms=102&force-stop=0&timeout=60&max-workers=2",
        ),
        // What PDM leaves out has the default of Proxmox.
        ("shutdown", "shutdown", json!({ "vms": [102] }), "vms=102"),
        (
            "hibernate",
            "suspend",
            json!({ "vms": [101] }),
            "vms=101&to-disk=1",
        ),
    ] {
        idle(&server).await;
        let upid = bulk(&fake, real);
        fake.forget_requests();
        let reply = pdm
            .json(Method::POST, &format!("{BULK}/{name}"), body)
            .await;
        assert_eq!(*reply.data(), format!("pve:node-a!{upid}"));
        let wanted = format!("POST /cluster/bulk-action/guest/{real} {form}");
        assert_eq!(sent(&fake), [wanted]);
    }
}

#[tokio::test]
async fn many_need_the_permission_on_each() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = one(&server, &admin, false).await;
    bulk(&fake, "shutdown");
    bulk(&fake, "suspend");
    fake.forget_requests();
    let on = |vmid: u32| json!([{ "node_id": id, "vmid": vmid, "privileges": ["VM.PowerMgmt"] }]);
    let client = Client::with(&server, &admin, "one", on(102)).await.pdm();
    let path = format!("{BULK}/shutdown");
    for ids in [json!([101, 102]), json!([101]), json!([999])] {
        let reply = client
            .json(Method::POST, &path, json!({ "vms": ids }))
            .await;
        assert_eq!(reply.plain(), (403, "permission check failed"));
    }
    assert!(nothing_sent(&fake));
    client
        .json(Method::POST, &path, json!({ "vms": [102] }))
        .await
        .data();
    fake.forget_requests();

    let path = format!("{BULK}/hibernate");
    let all = ["VM.PowerMgmt", "VM.Config.Disk", "Datastore.AllocateSpace"];
    for without in 0..all.len() {
        let mut few = all.to_vec();
        few.remove(without);
        let grants = json!([{ "privileges": few }]);
        let client = Client::with(&server, &admin, &format!("w{without}"), grants)
            .await
            .pdm();
        let reply = client
            .json(Method::POST, &path, json!({ "vms": [101] }))
            .await;
        assert_eq!(reply.status, 403, "{few:?}");
    }
    assert!(nothing_sent(&fake));
    let client = Client::with(&server, &admin, "three", json!([{ "privileges": all }])).await;
    let reply = client
        .pdm()
        .json(Method::POST, &path, json!({ "vms": [101] }))
        .await;
    reply.data();
}

#[tokio::test]
async fn many_says_what_is_wrong() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin, true).await;
    bulk(&fake, "shutdown");
    let client = Client::full(&server, &admin).await;
    let pdm = client.pdm();
    let path = format!("{BULK}/shutdown");
    // An empty list must never become every guest.
    for body in [
        json!({}),
        json!({ "vms": [] }),
        json!({ "vms": [5] }),
        json!({ "vms": ["x"] }),
    ] {
        let reply = pdm.json(Method::POST, &path, body.clone()).await;
        assert_eq!(reply.status, 400, "{body}");
    }
    let reply = pdm
        .json(Method::POST, &path, json!({ "vms": [102, 555] }))
        .await;
    assert_eq!(reply.plain(), (404, "no such vmid"));
    assert!(nothing_sent(&fake));
    client
        .post("/nodes/node-a/lxc/1000102/status/reboot", &[])
        .await
        .data();
    fake.forget_requests();
    let reply = pdm
        .json(Method::POST, &path, json!({ "vms": [101, 102] }))
        .await;
    assert_eq!(reply.status, 400);
    assert!(
        reply.text.contains("lock-102") || reply.text.contains("pve-config-102"),
        "{}",
        reply.text
    );
    assert!(nothing_sent(&fake));
    // The format of Proxmox cannot say which node.
    let reply = client
        .post("/cluster/bulk-action/guest/shutdown", &[("vms", "1000102")])
        .await;
    assert_eq!(reply.status, 501);
}
