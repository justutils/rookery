//! One action on many guests of a node: one task of Proxmox, and one outcome for each guest.

mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::client::until;
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};

const UPID: &str = "UPID:node-a:0000000A:00000001:6B49D200:bulkshutdown::user@pve!panel:";
const BULK: &str = "/cluster/bulk-action/guest";

/// Three containers and a VM. Each one is `running`, `stopped`, `paused` or `suspended`.
fn guests(fake: &FakePve, [a, b, c, vm]: [&str; 4]) {
    let entry = |vmid: u32, state: &str| {
        let status = match state {
            "suspended" | "stopped" => "stopped",
            _ => "running",
        };
        json!({ "vmid": vmid, "name": format!("guest-{vmid}"), "status": status, "uptime": 5,
            "qmpstatus": state, "lock": if state == "suspended" { "suspended" } else { "" } })
    };
    let list = json!([entry(102, a), entry(103, b), entry(104, c)]);
    fake.respond("GET", "/nodes/node-a/lxc", 200, list);
    fake.respond("GET", "/nodes/node-a/qemu", 200, json!([entry(101, vm)]));
}

fn task(fake: &FakePve, answer: Value) {
    let path = format!("/nodes/node-a/tasks/{UPID}/status");
    fake.respond("GET", &path, 200, answer);
}

fn running() -> Value {
    json!({ "status": "running" })
}

fn ended(text: &str) -> Value {
    json!({ "status": "stopped", "exitstatus": text })
}

async fn node(server: &TestServer, admin: &Admin<'_>) -> (FakePve, i64) {
    let fake = FakePve::start().await;
    guests(&fake, ["running"; 4]);
    task(&fake, running());
    for action in ["start", "shutdown", "suspend"] {
        fake.respond("POST", &format!("{BULK}/{action}"), 200, json!(UPID));
    }
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(&fake))
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    until(|| server.state.guests.get(id, 101).is_ok()).await;
    (fake, id)
}

async fn many(
    (server, admin): (&TestServer, &Admin<'_>),
    id: i64,
    action: &str,
    ids: &[u32],
) -> (u16, Value) {
    let identity = |vmid| {
        let guest = server.state.guests.get(id, vmid);
        guest.map_or("1".to_owned(), |guest| guest.identity)
    };
    let guests = ids.iter();
    let guests = guests.map(|vmid| json!({ "vmid": vmid, "identity": identity(*vmid) }));
    let body = json!({ "action": action, "guests": guests.collect::<Vec<_>>() });
    let path = format!("/api/nodes/{id}/many");
    admin.send(Method::POST, &path, body).await
}

/// The ID, the step and the outcome of each job.
fn jobs(server: &TestServer) -> Vec<(u32, String)> {
    let jobs = server.state.jobs.snapshot().into_iter();
    jobs.map(|job| {
        let job = json!(job);
        let end = job["outcome"].as_str().or(job["step"].as_str());
        (
            job["vmid"].as_u64().unwrap() as u32,
            end.unwrap().to_owned(),
        )
    })
    .collect()
}

fn all(list: &[(u32, &str)]) -> Vec<(u32, String)> {
    let list = list.iter();
    list.map(|(id, end)| (*id, (*end).to_owned())).collect()
}

fn sent(fake: &FakePve) -> Vec<String> {
    let all = fake.requests().into_iter();
    all.filter(|one| one.method == "POST")
        .map(|one| format!("{} {}", one.path, one.body))
        .collect()
}

async fn ended_all(server: &TestServer) {
    let done = || {
        let jobs = json!(server.state.jobs.snapshot());
        let mut jobs = jobs.as_array().unwrap().iter();
        jobs.all(|job| job["step"] == "done")
    };
    until(done).await;
}

fn state(server: &TestServer, id: i64, vmid: u32) -> Value {
    json!(server.state.guests.get(id, vmid).unwrap())["state"].clone()
}

async fn always(admin: &Admin<'_>, id: i64, ids: &[u32]) {
    for vmid in ids {
        let path = format!("/api/nodes/{id}/guests/{vmid}");
        let body = json!({ "mode": "always", "chosen": {} });
        assert_eq!(admin.send(Method::PUT, &path, body).await.0, 200);
    }
}

#[tokio::test]
async fn one_task_many_outcomes() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    fake.forget_requests();
    let (status, body) = many((&server, &admin), id, "shutdown", &[102, 103, 101]).await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["jobs"].as_array().unwrap().len(), 3);
    assert_eq!(body["left_out"], json!([]));
    assert!(body["jobs"][0]["together"].as_bool().unwrap());
    let running = [(102, "running"), (103, "running"), (101, "running")];
    assert_eq!(jobs(&server), all(&running));

    guests(&fake, ["stopped", "running", "running", "stopped"]);
    let text = "Some guests failed to shutdown 103";
    task(&fake, ended(text));
    ended_all(&server).await;
    assert_eq!(
        jobs(&server),
        all(&[(102, "ok"), (103, "failed"), (101, "ok")])
    );
    let failed = server.state.jobs.snapshot().remove(1);
    assert_eq!(failed.message, text);
    assert_eq!(sent(&fake).len(), 1);
}

#[tokio::test]
async fn stopped_ones_are_no_alarm() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    always(&admin, id, &[102, 103, 104]).await;
    many((&server, &admin), id, "shutdown", &[102, 103]).await;
    // One hangs for minutes, and the other is off all that time.
    guests(&fake, ["stopped", "running", "stopped", "running"]);
    for _ in 0..8 {
        server.state.poller.read_guests(id).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_ne!(state(&server, id, 102), "alarm");
    }
    assert_eq!(state(&server, id, 102), "stopped_by_user");
    // This one went off by itself.
    assert_eq!(state(&server, id, 104), "alarm");
    task(&fake, ended("Some guests failed to shutdown 103"));
    ended_all(&server).await;
    assert_eq!(state(&server, id, 102), "stopped_by_user");
    guests(&fake, ["stopped", "stopped", "stopped", "running"]);
    until(|| state(&server, id, 103) == "alarm").await;
}

#[tokio::test]
async fn busy_ones_are_left_out() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    guests(&fake, ["running", "running", "stopped", "paused"]);
    let other = UPID.replace("bulkshutdown:", "vzreboot:103");
    fake.respond(
        "POST",
        "/nodes/node-a/lxc/103/status/reboot",
        200,
        json!(other),
    );
    fake.respond(
        "GET",
        &format!("/nodes/node-a/tasks/{other}/status"),
        200,
        running(),
    );
    let path = format!("/api/nodes/{id}/guests/103/reboot");
    assert_eq!(admin.send(Method::POST, &path, json!({})).await.0, 202);
    until(|| sent(&fake).iter().any(|one| one.contains("reboot"))).await;
    fake.forget_requests();
    let (status, body) = many(
        (&server, &admin),
        id,
        "shutdown",
        &[101, 102, 103, 104, 555, 102],
    )
    .await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(
        body["left_out"],
        json!([
            { "vmid": 101, "why": "paused" }, { "vmid": 103, "why": "busy" },
            { "vmid": 104, "why": "already_so" }, { "vmid": 555, "why": "not_found" },
        ])
    );
    assert_eq!(body["jobs"].as_array().unwrap().len(), 1);
    assert_eq!(
        sent(&fake),
        [format!("{BULK}/shutdown vms=102&force-stop=0")]
    );

    // Nobody is left.
    fake.forget_requests();
    let (status, body) = many((&server, &admin), id, "hibernate", &[102, 104]).await;
    assert_eq!((status, &body["jobs"]), (202, &json!([])));
    assert_eq!(
        body["left_out"][1],
        json!({ "vmid": 104, "why": "not_a_vm" })
    );
    assert!(sent(&fake).is_empty());
}

#[tokio::test]
async fn start_takes_up_the_paused() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    guests(&fake, ["stopped", "running", "stopped", "paused"]);
    fake.forget_requests();
    let (_, body) = many((&server, &admin), id, "start", &[101, 102, 103]).await;
    assert_eq!(
        body["left_out"],
        json!([{ "vmid": 103, "why": "already_so" }])
    );
    assert_eq!(sent(&fake), [format!("{BULK}/start vms=101&vms=102")]);
    guests(&fake, ["running", "running", "stopped", "paused"]);
    task(&fake, ended("Some guests failed to start: 101"));
    ended_all(&server).await;
    assert_eq!(jobs(&server), all(&[(101, "failed"), (102, "ok")]));
}

#[tokio::test]
async fn hibernated_together() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    fake.forget_requests();
    let (status, body) = many((&server, &admin), id, "hibernate", &[101]).await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(sent(&fake), [format!("{BULK}/suspend vms=101&to-disk=1")]);
    // Off without its RAM on the disk is not what was asked.
    guests(&fake, ["running", "running", "running", "stopped"]);
    task(&fake, ended("WARNINGS: 1"));
    ended_all(&server).await;
    assert_eq!(jobs(&server), all(&[(101, "failed")]));
}

#[tokio::test]
async fn another_guest_took_the_id() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    fake.forget_requests();
    for identity in ["12345", ""] {
        let guests = json!([{ "vmid": 102, "identity": identity }]);
        let body = json!({ "action": "shutdown", "guests": guests });
        let path = format!("/api/nodes/{id}/many");
        let (status, body) = admin.send(Method::POST, &path, body).await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(
            body["left_out"],
            json!([{ "vmid": 102, "why": "not_found" }])
        );
    }
    assert!(sent(&fake).is_empty());
}

#[tokio::test]
async fn nobody_is_not_everybody() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    fake.forget_requests();
    let (status, body) = many((&server, &admin), id, "shutdown", &[]).await;
    assert_eq!((status, &body["jobs"]), (202, &json!([])));
    assert!(sent(&fake).is_empty());
}

#[tokio::test]
async fn restart_goes_on() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    fake.forget_requests();
    many((&server, &admin), id, "shutdown", &[102, 103, 101]).await;
    let server = server.restart().await;
    until(|| server.state.guests.get(id, 101).is_ok()).await;
    let looks = || {
        let all = fake.requests().into_iter();
        all.filter(|one| one.path.ends_with("/status") && one.path.contains(UPID))
            .count()
    };
    until(|| looks() > 3).await;
    guests(&fake, ["stopped", "stopped", "running", "running"]);
    task(&fake, ended("Some guests failed to shutdown 101"));
    ended_all(&server).await;
    assert_eq!(
        jobs(&server),
        all(&[(102, "ok"), (103, "ok"), (101, "failed")])
    );
    assert_eq!(sent(&fake).len(), 1);
}

#[tokio::test]
async fn silence_is_unknown() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    many((&server, &admin), id, "shutdown", &[102, 103]).await;
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    server.clock.advance(3600);
    ended_all(&server).await;
    assert_eq!(jobs(&server), all(&[(102, "unknown"), (103, "unknown")]));
}

#[tokio::test]
async fn refused_by_the_node() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    fake.respond("POST", &format!("{BULK}/shutdown"), 403, Value::Null);
    let (status, body) = many((&server, &admin), id, "shutdown", &[102, 103]).await;
    assert_eq!(status, 403, "{body}");
    // Nothing was done to anybody.
    assert_eq!(jobs(&server), all(&[]));
    // Here nobody knows.
    fake.respond("POST", &format!("{BULK}/shutdown"), 596, Value::Null);
    let (status, body) = many((&server, &admin), id, "shutdown", &[102, 103]).await;
    assert_eq!(status, 202, "{body}");
    ended_all(&server).await;
    assert_eq!(jobs(&server), all(&[(102, "unknown"), (103, "unknown")]));
}

#[tokio::test]
async fn old_node() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    let text = include_str!("fixtures/pve/node-status.json");
    let mut status: Value = serde_json::from_str(text).unwrap();
    status["pveversion"] = json!("pve-manager/9.0.11/x");
    fake.respond("GET", "/nodes/node-a/status", 200, status);
    admin
        .wait_for(id, |entry| entry["pve_version"] == "9.0.11")
        .await;
    fake.forget_requests();
    let (status, body) = many((&server, &admin), id, "start", &[102]).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("bulk_needs_9_0_13"))
    );
    assert!(sent(&fake).is_empty());
}

#[tokio::test]
async fn stop_passes() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    many((&server, &admin), id, "shutdown", &[102, 103]).await;
    let other = UPID.replace("bulkshutdown:", "vzstop:103");
    fake.respond(
        "POST",
        "/nodes/node-a/lxc/103/status/stop",
        200,
        json!(other),
    );
    fake.respond(
        "GET",
        &format!("/nodes/node-a/tasks/{other}/status"),
        200,
        ended("OK"),
    );
    let path = format!("/api/nodes/{id}/guests/103/stop");
    let (status, body) = admin.send(Method::POST, &path, json!({})).await;
    assert_eq!(status, 202, "{body}");
    guests(&fake, ["stopped", "stopped", "running", "running"]);
    task(&fake, ended("Some guests failed to shutdown 103"));
    ended_all(&server).await;
    assert_eq!(jobs(&server), all(&[(102, "ok"), (103, "ok"), (103, "ok")]));
}

/// The list of the guests cannot be read, as when the node is busy.
fn unreadable(fake: &FakePve) {
    for kind in ["lxc", "qemu"] {
        let path = format!("/nodes/node-a/{kind}");
        fake.respond("GET", &path, 500, json!("busy"));
    }
}

#[tokio::test]
async fn good_end_without_a_last_reading() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    always(&admin, id, &[102, 103]).await;
    many((&server, &admin), id, "shutdown", &[102, 103]).await;
    unreadable(&fake);
    task(&fake, ended("OK"));
    ended_all(&server).await;
    assert_eq!(jobs(&server), all(&[(102, "ok"), (103, "ok")]));
    guests(&fake, ["stopped", "stopped", "running", "running"]);
    for _ in 0..4 {
        server.state.poller.read_guests(id).await.unwrap();
    }
    assert_eq!(state(&server, id, 102), "stopped_by_user");
    assert_eq!(state(&server, id, 103), "stopped_by_user");
}

#[tokio::test]
async fn last_reading_is_tried_again() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = node(&server, &admin).await;
    always(&admin, id, &[102, 103]).await;
    many((&server, &admin), id, "shutdown", &[102, 103]).await;
    unreadable(&fake);
    fake.forget_requests();
    task(&fake, ended("Some guests failed to shutdown 103"));
    until(|| {
        fake.requests()
            .iter()
            .any(|one| one.path.ends_with("/lxc") || one.path.ends_with("/qemu"))
    })
    .await;
    guests(&fake, ["stopped", "running", "running", "running"]);
    ended_all(&server).await;
    assert_eq!(jobs(&server), all(&[(102, "ok"), (103, "failed")]));
}
