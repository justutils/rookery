//! The API that looks like Proxmox: what changes something.

mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::client::{Client, add, until};
use support::fake_pve::{FakePve, Recorded};
use support::{Admin, TestServer};

const CT: &str = "/nodes/node-a/lxc/1000102";
const VM: &str = "/nodes/node-a/qemu/1000101";
const REAL_CT: &str = "/nodes/node-a/lxc/102";
const REAL_VM: &str = "/nodes/node-a/qemu/101";

fn upid(kind: &str, vmid: u32) -> String {
    format!("UPID:node-a:0000000A:00000001:6B49D200:{kind}:{vmid}:user@pve!panel:")
}

fn guests(fake: &FakePve, status: &str) {
    for (path, vmid) in [("lxc", 102), ("qemu", 101)] {
        let name = format!("guest-{vmid}");
        let list = json!([{ "vmid": vmid, "name": name, "status": status, "uptime": 5 }]);
        fake.respond("GET", &format!("/nodes/node-a/{path}"), 200, list);
        let current = format!("/nodes/node-a/{path}/{vmid}/status/current");
        fake.respond(
            "GET",
            &current,
            200,
            json!({ "vmid": vmid, "status": status }),
        );
    }
}

fn task(fake: &FakePve, upid: &str, answer: Value) {
    let path = format!("/nodes/node-a/tasks/{upid}/status");
    fake.respond("GET", &path, 200, answer);
}

fn running() -> Value {
    json!({ "status": "running" })
}

/// Makes the node answer to a call with a task that does not end.
fn accept(fake: &FakePve, method: &str, path: &str, kind: &str, vmid: u32) -> String {
    let upid = upid(kind, vmid);
    fake.respond(method, path, 200, json!(upid));
    task(fake, &upid, running());
    upid
}

/// What changes something on the node.
fn changes(fake: &FakePve) -> Vec<Recorded> {
    let mut all = fake.requests();
    all.retain(|one| one.method != "GET");
    all
}

fn sent(fake: &FakePve) -> Vec<String> {
    let all = changes(fake).into_iter();
    all.map(|one| format!("{} {} {}{}", one.method, one.path, one.query, one.body))
        .collect()
}

async fn with<'a>(server: &'a TestServer, admin: &Admin<'_>, privileges: &[&str]) -> Client<'a> {
    let name = format!("only{}", server.state.tokens.list().len());
    Client::with(server, admin, &name, json!([{ "privileges": privileges }])).await
}

async fn record(admin: &Admin<'_>) -> Vec<Value> {
    let (status, body) = admin.get("/api/tokens/actions").await;
    assert_eq!(status, 200, "{body}");
    body.as_array().unwrap().clone()
}

#[tokio::test]
async fn start_gives_the_task_id() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "stopped");
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let real = accept(
        &fake,
        "POST",
        &format!("{REAL_CT}/status/start"),
        "vzstart",
        102,
    );

    let reply = client.post(&format!("{CT}/status/start"), &[]).await;
    let given = reply.data().as_str().unwrap().to_owned();
    assert_eq!(given, upid("vzstart", 1000102));
    let path = format!("/nodes/node-a/tasks/{given}/status");
    assert_eq!(client.get(&path).await.data()["status"], "running");

    // The pages show it, and see it end.
    let job = |step: &str| {
        let jobs = json!(server.state.jobs.snapshot());
        let jobs = jobs.as_array().unwrap().clone();
        jobs.iter().any(|job| {
            job["upid"] == json!(real)
                && job["node_id"] == json!(id)
                && job["vmid"] == 102
                && job["action"] == "start"
                && job["step"] == step
        })
    };
    assert!(job("running"));
    task(
        &fake,
        &real,
        json!({ "status": "stopped", "exitstatus": "OK" }),
    );
    until(|| job("done")).await;
}

#[tokio::test]
async fn guest_stopped_by_the_api_is_no_alarm() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "running");
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let path = format!("{REAL_CT}/status/shutdown");
    let real = accept(&fake, "POST", &path, "vzshutdown", 102);
    client
        .post(&format!("{CT}/status/shutdown"), &[])
        .await
        .data();
    guests(&fake, "stopped");
    task(
        &fake,
        &real,
        json!({ "status": "stopped", "exitstatus": "OK" }),
    );
    let view = || json!(server.state.guests.get(id, 102).unwrap());
    until(|| view()["state"] == "stopped_by_user").await;
}

#[tokio::test]
async fn guest_with_an_action_is_locked() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "running");
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    accept(
        &fake,
        "POST",
        &format!("{REAL_CT}/snapshot"),
        "vzsnapshot",
        102,
    );
    accept(
        &fake,
        "POST",
        &format!("{REAL_VM}/status/shutdown"),
        "qmshutdown",
        101,
    );
    accept(
        &fake,
        "POST",
        &format!("{REAL_VM}/status/stop"),
        "qmstop",
        101,
    );

    let form = [("snapname", "before"), ("description", "a & b")];
    let reply = client.post(&format!("{CT}/snapshot"), &form).await;
    assert_eq!(reply.data(), &json!(upid("vzsnapshot", 1000102)));
    fake.forget_requests();
    let reply = client.post(&format!("{CT}/status/shutdown"), &[]).await;
    assert_eq!(reply.error(), (500, "CT is locked (snapshot)"));

    client
        .post(&format!("{VM}/status/shutdown"), &[])
        .await
        .data();
    let reply = client.post(&format!("{VM}/status/reboot"), &[]).await;
    let text = "can't lock file '/var/lock/qemu-server/lock-1000101.conf' - got timeout";
    assert_eq!(reply.error(), (500, text));
    // A stop may overrule a shutdown. The node decides.
    let form = [("overrule-shutdown", "1")];
    client
        .post(&format!("{VM}/status/stop"), &form)
        .await
        .data();
    assert_eq!(
        sent(&fake),
        [
            format!("POST {REAL_VM}/status/shutdown "),
            format!("POST {REAL_VM}/status/stop overrule-shutdown=1"),
        ]
    );
}

#[tokio::test]
async fn refusal_of_the_node_passes_unchanged() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "running");
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let path = format!("{REAL_CT}/status/start");
    fake.respond("POST", &path, 500, json!("CT 102 already running"));
    for _ in 0..2 {
        let reply = client.post(&format!("{CT}/status/start"), &[]).await;
        assert_eq!(reply.error(), (500, "CT 1000102 already running"));
    }
    // Nothing happened, so the pages have nothing to show.
    assert_eq!(json!(server.state.jobs.snapshot()), json!([]));
    // A container is not a VM.
    fake.respond(
        "POST",
        "/nodes/node-a/qemu/102/status/start",
        500,
        json!("no such VM"),
    );
    let reply = client
        .post("/nodes/node-a/qemu/1000102/status/start", &[])
        .await;
    assert_eq!(reply.error(), (500, "no such VM"));
    assert_eq!(json!(server.state.jobs.snapshot()), json!([]));
}

#[tokio::test]
async fn options_of_the_actions_pass() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "running");
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let snapshot = format!("{REAL_CT}/snapshot/before");
    let calls = [
        ("POST", format!("{REAL_CT}/status/shutdown"), "vzshutdown"),
        ("DELETE", snapshot.clone(), "vzdelsnapshot"),
        ("POST", format!("{snapshot}/rollback"), "vzrollback"),
    ];
    for (method, path, kind) in &calls {
        fake.respond(method, path, 200, json!(upid(kind, 102)));
        task(
            &fake,
            &upid(kind, 102),
            json!({ "status": "stopped", "exitstatus": "OK" }),
        );
    }
    let idle = || {
        let jobs = json!(server.state.jobs.snapshot());
        jobs.as_array()
            .unwrap()
            .iter()
            .all(|job| job["step"] == "done")
    };
    fake.forget_requests();
    let form = [("timeout", "5"), ("forceStop", "1")];
    client
        .post(&format!("{CT}/status/shutdown"), &form)
        .await
        .data();
    until(idle).await;
    let path = format!("{CT}/snapshot/before");
    client
        .send(Method::DELETE, &format!("{path}?force=1"), &[])
        .await
        .data();
    until(idle).await;
    client.post(&format!("{path}/rollback"), &[]).await.data();
    until(idle).await;
    client
        .post(&format!("{path}/rollback"), &[("start", "1")])
        .await
        .data();
    assert_eq!(
        sent(&fake),
        [
            format!("POST {REAL_CT}/status/shutdown timeout=5&forceStop=1"),
            format!("DELETE {snapshot} force=1"),
            // Nothing starts that nobody asked for.
            format!("POST {snapshot}/rollback "),
            format!("POST {snapshot}/rollback start=1"),
        ]
    );
}

/// Going back can turn a guest on or off, which has its own privilege.
#[tokio::test]
async fn rollback_that_changes_the_power_needs_its_privilege() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "running");
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = with(&server, &admin, &["VM.Snapshot.Rollback"]).await;
    let snapshots = json!([
        { "name": "plain", "snaptime": 1 },
        { "name": "with-memory", "snaptime": 1, "vmstate": 1 },
        { "name": "current" },
    ]);
    fake.respond("GET", &format!("{REAL_VM}/snapshot"), 200, snapshots);
    let done = json!({ "status": "stopped", "exitstatus": "OK" });
    for (path, name, kind, vmid) in [
        (REAL_CT, "plain", "vzrollback", 102),
        (REAL_VM, "plain", "qmrollback", 101),
        (REAL_VM, "with-memory", "qmrollback", 101),
    ] {
        let path = format!("{path}/snapshot/{name}/rollback");
        fake.respond("POST", &path, 200, json!(upid(kind, vmid)));
        task(&fake, &upid(kind, vmid), done.clone());
    }
    let idle = || {
        let jobs = json!(server.state.jobs.snapshot());
        jobs.as_array()
            .unwrap()
            .iter()
            .all(|job| job["step"] == "done")
    };
    for (status, guest, name, form, good) in [
        ("running", CT, "plain", "0", false),
        ("running", CT, "plain", "1", true),
        ("stopped", CT, "plain", "1", false),
        ("stopped", CT, "plain", "0", true),
        ("running", VM, "plain", "0", false),
        ("running", VM, "with-memory", "0", true),
        ("stopped", VM, "with-memory", "0", false),
        ("stopped", VM, "plain", "0", true),
    ] {
        guests(&fake, status);
        fake.forget_requests();
        let path = format!("{guest}/snapshot/{name}/rollback");
        let reply = client.post(&path, &[("start", form)]).await;
        let case = format!("{status} {guest} {name} {form}");
        if good {
            assert_eq!(reply.status, 200, "{case}: {}", reply.reason);
            until(idle).await;
        } else {
            let id = guest.rsplit('/').next().unwrap();
            let text = format!("Permission check failed (/vms/{id}, VM.PowerMgmt)");
            assert_eq!(reply.error(), (403, &*text), "{case}");
            assert_eq!(sent(&fake), [""; 0], "{case}");
        }
    }
}

#[tokio::test]
async fn each_option_needs_its_privilege() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    fake.respond("PUT", &format!("{REAL_CT}/config"), 200, Value::Null);
    fake.respond("PUT", &format!("{REAL_VM}/config"), 200, Value::Null);
    let real = accept(&fake, "POST", &format!("{REAL_VM}/config"), "qmconfig", 101);
    let path = |guest| format!("{guest}/config");
    fake.forget_requests();
    for (privilege, guest, option) in [
        ("VM.Config.CPU", CT, "cores"),
        ("VM.Config.CPU", VM, "sockets"),
        ("VM.Config.Memory", CT, "swap"),
        ("VM.Config.Memory", VM, "memory"),
        ("VM.Config.Network", CT, "hostname"),
        ("VM.Config.Options", VM, "name"),
        ("VM.Config.Options", CT, "onboot"),
        ("VM.Config.Options", VM, "tags"),
        ("VM.Config.Options", CT, "description"),
    ] {
        let others = [
            "VM.Config.CPU",
            "VM.Config.Memory",
            "VM.Config.Network",
            "VM.Config.Options",
        ];
        let others: Vec<_> = others.into_iter().filter(|one| *one != privilege).collect();
        let without = with(&server, &admin, &others).await;
        let id = guest.rsplit('/').next().unwrap();
        let text = format!("Permission check failed (/vms/{id}, {privilege})");
        for form in [(option, "1"), ("delete", option), ("revert", option)] {
            let reply = without.send(Method::PUT, &path(guest), &[form]).await;
            assert_eq!(reply.error(), (403, &*text), "{form:?}");
        }
        assert_eq!(sent(&fake), [""; 0], "{option}");
        let only = with(&server, &admin, &[privilege]).await;
        let form = [(option, "1"), ("digest", "abc")];
        only.send(Method::PUT, &path(guest), &form).await.data();
        assert_eq!(sent(&fake).len(), 1, "{option}");
        fake.forget_requests();
    }
    // One that is missing is enough to stop them all.
    let client = with(&server, &admin, &["VM.Config.Memory"]).await;
    let form = [("memory", "512"), ("cores", "2")];
    let reply = client.send(Method::PUT, &path(CT), &form).await;
    let text = "Permission check failed (/vms/1000102, VM.Config.CPU)";
    assert_eq!(reply.error(), (403, text));
    let none = with(&server, &admin, &["VM.Audit"]).await;
    let reply = none.send(Method::PUT, &path(CT), &form).await;
    let text = "Permission check failed (/vms/1000102, VM.Config.Disk|VM.Config.CPU|\
                VM.Config.Memory|VM.Config.Network|VM.Config.Options)";
    assert_eq!(reply.error(), (403, text));
    assert_eq!(sent(&fake), [""; 0]);

    // This one works in the background, and the task is its own.
    let reply = client.post(&path(VM), &[("memory", "2048")]).await;
    let given = reply.data().as_str().unwrap().to_owned();
    assert_eq!(given, real.replace(":101:", ":1000101:"));
    let path = format!("/nodes/node-a/tasks/{given}/status");
    client.get(&path).await.data();
}

#[tokio::test]
async fn other_options_are_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let config = format!("{CT}/config");
    let start = format!("{CT}/status/start");
    fake.forget_requests();
    for (method, path, name, value) in [
        (Method::PUT, &config, "net0", "name=eth0"),
        (Method::PUT, &config, "skiplock", "1"),
        (Method::PUT, &config, "delete", "net0"),
        (Method::PUT, &config, "delete", "cores,net0"),
        (Method::PUT, &config, "delete", "cores\u{a0}net0"),
        (Method::PUT, &config, "revert", "mp0"),
        (Method::PUT, &config, "delete", "digest"),
        (Method::POST, &start, "skiplock", "1"),
        (Method::POST, &format!("{CT}/snapshot"), "vmstate", "1"),
        (
            Method::POST,
            &"/nodes/node-a/status".to_owned(),
            "command",
            "halt",
        ),
        (
            Method::POST,
            &"/nodes/node-a/status".to_owned(),
            "node",
            "node-b",
        ),
    ] {
        let reply = client.send(method, path, &[(name, value)]).await;
        let text = "Parameter verification failed.";
        assert_eq!(reply.error(), (400, text), "{name}={value}");
        assert!(reply.body["errors"][name].is_string(), "{name}={value}");
    }
    let reply = client.post("/nodes/node-a/status", &[]).await;
    let text = "property is missing and it is not optional";
    assert_eq!(reply.body["errors"], json!({ "command": text }));
    // Guests are not created or deleted here yet.
    let reply = client.send(Method::DELETE, CT, &[]).await;
    assert_eq!(reply.status, 501);
    assert_eq!(sent(&fake), [""; 0]);
}

#[tokio::test]
async fn action_never_repeats() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "stopped");
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let path = format!("{REAL_CT}/status/start");
    let slow = Duration::from_secs(30);
    fake.respond_after(slow, "POST", &path, 200, json!("UPID"));
    fake.forget_requests();
    let action = format!("{CT}/status/start");
    let action = client.post(&action, &[]);
    let cut = async {
        until(|| changes(&fake).len() == 1).await;
        fake.stop();
    };
    let (reply, ()) = tokio::join!(action, cut);
    assert_eq!(reply.error(), (596, "Connection reset by peer"));
    assert_eq!(changes(&fake).len(), 1);
    // Nobody knows if the node did it.
    let jobs = json!(server.state.jobs.snapshot());
    assert_eq!(jobs[0]["outcome"], "unknown");
    assert_eq!(jobs[0]["reason"], "no_answer");

    // A node that is off does not turn on for this.
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    let reply = client.post(&format!("{VM}/status/start"), &[]).await;
    assert_eq!(reply.error(), (595, "No route to host"));
    let reply = client
        .post("/nodes/node-a/status", &[("command", "reboot")])
        .await;
    assert_eq!(reply.error(), (595, "No route to host"));
    assert_eq!(
        json!(server.state.jobs.snapshot())
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn every_change_is_recorded() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "stopped");
    let admin = server.set_up().await;
    let node = add(&server, &admin, &fake, json!({})).await;
    let client = with(
        &server,
        &admin,
        &["VM.PowerMgmt", "VM.Audit", "VM.Config.CPU"],
    )
    .await;
    accept(
        &fake,
        "POST",
        &format!("{REAL_CT}/status/start"),
        "vzstart",
        102,
    );
    fake.respond(
        "PUT",
        &format!("{REAL_VM}/config"),
        500,
        json!("VM is locked (backup)"),
    );

    client.post(&format!("{CT}/status/start"), &[]).await.data();
    let form = [("cores", "2"), ("digest", "abc")];
    client
        .send(Method::PUT, &format!("{VM}/config"), &form)
        .await;
    client
        .post(&format!("{CT}/snapshot"), &[("snapname", "x")])
        .await;
    client
        .post("/nodes/node-x/status", &[("command", "reboot")])
        .await;
    // Reading leaves no trace.
    client.get(&format!("{CT}/config")).await.data();

    let record = record(&admin).await;
    let short: Vec<_> = record
        .iter()
        .map(|one| {
            json!([
                one["token"],
                one["method"],
                one["call"],
                one["node_id"],
                one["vmid"],
                one["guest"],
                one["options"],
                one["status"],
                one["message"],
            ])
        })
        .collect();
    let name = "only0";
    assert_eq!(
        json!(short),
        json!([
            [
                name,
                "POST",
                "/nodes/{node}/status",
                null,
                null,
                "",
                ["command"],
                403,
                "Permission check failed (/nodes/node-x, Sys.PowerMgmt)"
            ],
            [
                name,
                "POST",
                "/nodes/{node}/lxc/{vmid}/snapshot",
                node,
                102,
                "guest-102",
                ["snapname"],
                403,
                "Permission check failed (/vms/1000102, VM.Snapshot)"
            ],
            [
                name,
                "PUT",
                "/nodes/{node}/qemu/{vmid}/config",
                node,
                101,
                "guest-101",
                ["cores", "digest"],
                500,
                "VM is locked (backup)"
            ],
            [
                name,
                "POST",
                "/nodes/{node}/lxc/{vmid}/status/start",
                node,
                102,
                "guest-102",
                [],
                200,
                ""
            ],
        ])
    );
    assert_eq!(record[3]["upid"], json!(upid("vzstart", 102)));
    assert_eq!(record[3]["time"], json!(server.state.clock.now()));
    assert_eq!(record[0]["node"], "node-x");
    assert_eq!(record[1]["node"], "node-a");
}

#[tokio::test]
async fn record_keeps_a_thousand() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let client = with(&server, &admin, &["VM.Audit"]).await;
    server
        .state
        .db
        .call(|connection| {
            let sql = "WITH RECURSIVE many (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM many
                       WHERE n < 1000)
                       INSERT INTO api_actions (data) SELECT json_object('n', n) FROM many";
            Ok(connection.execute(sql, [])?)
        })
        .await
        .unwrap();
    for _ in 0..2 {
        client.post("/nodes/node-a/status", &[]).await;
    }
    let count = server.state.db.call(|connection| {
        let sql = "SELECT COUNT(*), MIN(id) FROM api_actions";
        let read = |row: &rusqlite::Row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?));
        Ok(connection.query_row(sql, [], read)?)
    });
    assert_eq!(count.await.unwrap(), (1000, 3));
}

#[tokio::test]
async fn own_task_needs_no_audit() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "stopped");
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = with(&server, &admin, &["VM.PowerMgmt"]).await;
    let other = with(&server, &admin, &["VM.PowerMgmt"]).await;
    let real = accept(
        &fake,
        "POST",
        &format!("{REAL_CT}/status/start"),
        "vzstart",
        102,
    );
    let log = format!("/nodes/node-a/tasks/{real}/log");
    fake.respond("GET", &log, 200, json!([{ "n": 1, "t": "TASK OK" }]));
    let entry = |upid: &str, id: &str| {
        json!({ "upid": upid, "id": id, "node": "node-a", "type": "vzstart",
                "user": "user@pve!panel", "starttime": 1, "status": "OK" })
    };
    let foreign = upid("vzstop", 102);
    let list = json!([entry(&foreign, "102"), entry(&real, "102")]);
    fake.respond("GET", "/nodes/node-a/tasks", 200, list);

    let reply = client.post(&format!("{CT}/status/start"), &[]).await;
    let own = reply.data().as_str().unwrap().to_owned();
    for what in ["status", "log"] {
        let path = format!("/nodes/node-a/tasks/{own}/{what}");
        client.get(&path).await.data();
        let text = "Permission check failed (/nodes/node-a, Sys.Audit)";
        assert_eq!(other.get(&path).await.error(), (403, text));
        let path = path.replace("vzstart", "vzstop");
        assert_eq!(client.get(&path).await.error(), (403, text));
    }
    // The node counts all of them, so the limit is not for it.
    let tasks = "/nodes/node-a/tasks?limit=1";
    let reply = client.get(tasks).await;
    assert_eq!(reply.data(), &json!([entry(&own, "1000102")]));
    assert_eq!(reply.body["total"], 1);
    assert_eq!(
        client.get("/nodes/node-a/tasks?start=1").await.data(),
        &json!([])
    );
    assert_eq!(other.get(tasks).await.data(), &json!([]));
}

#[tokio::test]
async fn node_shuts_down_with_sys_powermgmt() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake, json!({})).await;
    let client = with(&server, &admin, &["Sys.PowerMgmt"]).await;
    let other = with(&server, &admin, &["Sys.Audit", "VM.PowerMgmt"]).await;
    let form = [("command", "shutdown")];
    let text = "Permission check failed (/nodes/node-a, Sys.PowerMgmt)";
    let reply = other.post("/nodes/node-a/status", &form).await;
    assert_eq!(reply.error(), (403, text));
    fake.forget_requests();
    let reply = client.post("/nodes/node-a/status", &form).await;
    assert_eq!(reply.data(), &Value::Null);
    assert_eq!(sent(&fake), ["POST /nodes/node-a/status command=shutdown"]);
    // As from the pages, so it raises no alarm.
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "stopping")
        .await;
}

/// The list is some seconds old, so the node is asked who has the ID now.
#[tokio::test]
async fn permission_for_a_guest_is_checked_with_the_node() {
    support::POLL.with(|poll| poll.set(Duration::from_secs(3600)));
    let start = format!("{CT}/status/start");
    for (name, mac) in [("another", "88"), ("guest-102", "88")] {
        let (server, fake) = (TestServer::start().await, FakePve::start().await);
        guests(&fake, "stopped");
        let config = |name: &str, mac: &str| json!({ "hostname": name, "digest": "d", "net0": format!("name=eth0,hwaddr=02:00:00:00:00:{mac},ip=dhcp") });
        let path = format!("{REAL_CT}/config");
        fake.respond("GET", &path, 200, config("guest-102", "77"));
        let admin = server.set_up().await;
        let id = add(&server, &admin, &fake, json!({})).await;
        assert_eq!(
            admin.get(&format!("/api/nodes/{id}/guests/102")).await.0,
            200
        );
        let grants = json!([{ "node_id": id, "vmid": 102,
            "privileges": ["VM.Audit", "VM.PowerMgmt", "VM.Config.Options"] }]);
        let client = Client::with(&server, &admin, "one", grants).await;
        assert_eq!(client.get(&format!("{CT}/config")).await.status, 200);

        fake.respond("GET", &path, 200, config(name, mac));
        accept(
            &fake,
            "POST",
            &format!("{REAL_CT}/status/start"),
            "vzstart",
            102,
        );
        let refused = [
            client.post(&start, &[]).await,
            client
                .send(Method::PUT, &format!("{CT}/config"), &[("onboot", "1")])
                .await,
            client.get(&format!("{CT}/config")).await,
        ];
        for reply in refused {
            assert_eq!(reply.status, 403, "{name}: {}", reply.body);
        }
        assert!(sent(&fake).is_empty());
        // Who may do it on the whole node still can.
        let all = with(&server, &admin, &["VM.PowerMgmt"]).await;
        assert_eq!(all.post(&start, &[]).await.status, 200);
    }
}

/// Other tokens can fill the list of the latest actions.
#[tokio::test]
async fn own_task_is_known_after_many_other_actions() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "stopped");
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = with(&server, &admin, &["VM.PowerMgmt"]).await;
    let start = format!("{REAL_CT}/status/start");
    let real = accept(&fake, "POST", &start, "vzstart", 102);
    let reply = client.post(&format!("{CT}/status/start"), &[]).await;
    let own = reply.data().as_str().unwrap().to_owned();
    let work = |connection: &mut rusqlite::Connection| {
        let sql = "UPDATE sqlite_sequence SET seq = seq + 2000 WHERE name = 'api_actions'";
        Ok(connection.execute(sql, [])?)
    };
    server.state.db.call(work).await.unwrap();
    // This one pushes the first out of the list.
    let snapshot = format!("{CT}/snapshot");
    let refused = client.post(&snapshot, &[("snapname", "a")]).await;
    assert_eq!(refused.status, 403);
    assert_eq!(record(&admin).await.len(), 1);
    let log = format!("/nodes/node-a/tasks/{real}/log");
    fake.respond("GET", &log, 200, json!([]));
    let reply = client.get(&format!("/nodes/node-a/tasks/{own}/log")).await;
    assert_eq!(reply.data(), &json!([]));
}

#[tokio::test]
async fn hibernation_needs_the_disk_too() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "running");
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let real = format!("{REAL_VM}/status/suspend");
    accept(&fake, "POST", &real, "qmsuspend", 101);
    let path = format!("{VM}/status/suspend");
    let disk = &[("todisk", "1")];
    for (few, lacking) in [
        (&["VM.PowerMgmt"][..], "VM.Config.Disk"),
        (
            &["VM.PowerMgmt", "VM.Config.Disk"],
            "Datastore.AllocateSpace",
        ),
        (
            &["VM.Config.Disk", "Datastore.AllocateSpace"],
            "VM.PowerMgmt",
        ),
    ] {
        fake.forget_requests();
        let client = with(&server, &admin, few).await;
        let reply = client.post(&path, disk).await;
        assert_eq!(reply.status, 403, "{few:?}");
        assert!(reply.error().1.contains(lacking), "{}", reply.error().1);
        assert!(changes(&fake).is_empty());
    }
    let all = ["VM.PowerMgmt", "VM.Config.Disk", "Datastore.AllocateSpace"];
    let client = with(&server, &admin, &all).await;
    client.post(&path, disk).await.data();
    assert_eq!(sent(&fake), [format!("POST {real} todisk=1")]);
    let jobs = json!(server.state.jobs.snapshot());
    assert_eq!(jobs[0]["action"], "hibernate");
}

#[tokio::test]
async fn pause_needs_only_the_power() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    guests(&fake, "running");
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = with(&server, &admin, &["VM.PowerMgmt"]).await;
    for (action, form, body) in [
        ("suspend", &[("todisk", "0")][..], "todisk=0"),
        ("resume", &[], ""),
        ("reset", &[], ""),
    ] {
        let real = format!("{REAL_VM}/status/{action}");
        let upid = accept(&fake, "POST", &real, &format!("qm{action}"), 101);
        task(
            &fake,
            &upid,
            json!({ "status": "stopped", "exitstatus": "OK" }),
        );
        fake.forget_requests();
        client
            .post(&format!("{VM}/status/{action}"), form)
            .await
            .data();
        assert_eq!(sent(&fake), [format!("POST {real} {body}")]);
        let done = || {
            let jobs = json!(server.state.jobs.snapshot());
            jobs.as_array()
                .unwrap()
                .iter()
                .all(|job| job["step"] == "done")
        };
        until(done).await;
    }
    // Containers have none of them.
    for action in ["suspend", "resume", "reset"] {
        let path = format!("{CT}/status/{action}");
        assert_eq!(client.post(&path, &[]).await.status, 501);
    }
}
