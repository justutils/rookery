//! The updates that the agent of a guest installs.

mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::agent::{CARD, add, call, invite, joined, report, result, told};
use support::fake_pve::FakePve;
use support::{Admin, TestServer};

const LXC: &str = "/nodes/node-a/lxc";
const UPID: &str = "UPID:node-a:0000000A:00000001:6B49D200:vzsnapshot:102:user@pve!panel:";
const REPORT: &str = "agent\t1\nsystem\tdebian 13\nupdates\tyes\n\
    source\tapt\tPackages\tyes\nitem\tapt\tbash\t5.1\t5.2\t\n\
    source\tpihole\tPi-hole\tno\nitem\tpihole\tCore\tv1\tv2\t\n";
const GOOD: &str = "outcome\tgood\n\nall done\n";

fn snapshot_task(fake: &FakePve, answer: Value) {
    fake.respond("POST", &format!("{LXC}/102/snapshot"), 200, json!(UPID));
    let path = format!("/nodes/node-a/tasks/{UPID}/status");
    fake.respond("GET", &path, 200, answer);
}

fn ended(text: &str) -> Value {
    json!({ "status": "stopped", "exitstatus": text })
}

async fn ready(server: &TestServer, admin: &Admin<'_>, fake: &FakePve) -> (i64, String) {
    let id = add(admin, fake).await;
    let key = joined(server, &invite(admin, id).await).await;
    report(server, &key, REPORT).await;
    (id, key)
}

async fn ask_install(admin: &Admin<'_>, id: i64, source: &str, snapshot: bool) -> (u16, Value) {
    let path = format!("/api/nodes/{id}/guests/102/updates/install");
    let body = json!({ "source": source, "snapshot": snapshot });
    admin.send(Method::POST, &path, body).await
}

async fn install(admin: &Admin<'_>, id: i64, snapshot: bool) -> i64 {
    let (status, job) = ask_install(admin, id, "apt", snapshot).await;
    assert_eq!((status, &job["action"]), (202, &json!("update")), "{job}");
    job["id"].as_i64().unwrap()
}

fn job(server: &TestServer, id: i64) -> Value {
    let jobs = server.state.jobs.snapshot();
    json!(jobs.iter().find(|job| job.id == id))
}

async fn wait(server: &TestServer, id: i64, step: &str) -> Value {
    for _ in 0..500 {
        let found = job(server, id);
        if found["step"] == step {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("not {step}: {}", job(server, id));
}

fn how(job: &Value) -> (&str, &str) {
    let text = |name: &str| job[name].as_str().unwrap_or_default();
    (text("outcome"), text("reason"))
}

fn snapshots(fake: &FakePve) -> Vec<String> {
    let sent = fake.requests().into_iter();
    let sent = sent.filter(|one| one.method == "POST" && one.path.ends_with("/snapshot"));
    sent.map(|one| one.body).collect()
}

#[tokio::test]
async fn snapshot_comes_first() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    snapshot_task(&fake, json!({ "status": "running" }));
    let number = install(&admin, id, true).await;
    wait(&server, number, "running").await;
    assert_eq!(told(&server, &key).await, "nothing");
    snapshot_task(&fake, ended("OK"));
    let waiting = wait(&server, number, "waiting_for_agent").await;
    // 1_800_000_000 seconds.
    let name = "rookery-20270115-080000";
    assert_eq!(waiting["update"]["snapshot"], name);
    assert_eq!(waiting["detail"], "Packages");
    let sent = snapshots(&fake);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains(name) && sent[0].contains("description=Before"));
    assert_eq!(told(&server, &key).await, format!("update {number} apt"));
    assert_eq!(job(&server, number)["step"], "running");
    assert_eq!(told(&server, &key).await, "nothing");
    let what = format!("progress/{number}");
    let sent = call(&server, &key, CARD, &what, "half\u{1b}[1m way\rdone <b>\n").await;
    assert_eq!(sent.status(), 204);
    let output = format!("/api/jobs/{number}/output");
    assert_eq!(
        admin.get(&output).await,
        (200, json!({ "text": "done <b>\n" }))
    );
    assert_eq!(result(&server, &key, number, GOOD).await, 204);
    assert_eq!(how(&wait(&server, number, "done").await), ("ok", ""));
    assert_eq!(admin.get(&output).await.1["text"], "all done\n");
    assert_eq!(server.get(&output).await.status(), 401);
}

#[tokio::test]
async fn no_snapshot_no_update() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    snapshot_task(&fake, ended("no space left"));
    let number = install(&admin, id, true).await;
    let done = wait(&server, number, "done").await;
    assert_eq!(how(&done), ("failed", "snapshot_failed"));
    assert_eq!(done["message"], "no space left");
    fake.respond("POST", &format!("{LXC}/102/snapshot"), 500, Value::Null);
    let number = install(&admin, id, true).await;
    let done = wait(&server, number, "done").await;
    assert_eq!(how(&done), ("failed", "snapshot_failed"));
    assert_eq!(told(&server, &key).await, "nothing");
}

#[tokio::test]
async fn silent_agent_gets_nothing_later() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    let number = install(&admin, id, false).await;
    wait(&server, number, "waiting_for_agent").await;
    assert!(snapshots(&fake).is_empty());
    server.clock.advance(301);
    // It is too late at once, not only when Rookery notices.
    assert_eq!(told(&server, &key).await, "nothing");
    let done = wait(&server, number, "done").await;
    assert_eq!(how(&done), ("failed", "agent_silent"));
    assert_eq!(told(&server, &key).await, "nothing");
}

#[tokio::test]
async fn silence_is_unknown() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    let number = install(&admin, id, false).await;
    assert_eq!(told(&server, &key).await, format!("update {number} apt"));
    server.clock.advance(1700);
    let what = format!("progress/{number}");
    call(&server, &key, CARD, &what, "slow").await;
    server.clock.advance(1700);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(job(&server, number)["step"], "running");
    server.clock.advance(101);
    let done = wait(&server, number, "done").await;
    assert_eq!(how(&done), ("unknown", "agent_lost"));
    assert_eq!(result(&server, &key, number, GOOD).await, 204);
    assert_eq!(how(&job(&server, number)), ("ok", ""));
    // The first word counts.
    let bad = "outcome\tbad\nreason\tnot_verified\n\n";
    assert_eq!(result(&server, &key, number, bad).await, 204);
    assert_eq!(how(&job(&server, number)), ("ok", ""));
}

async fn known(server: &TestServer, id: i64) {
    while server.state.guests.identity(id, 102).is_none() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A rollback of the guest that hosts Rookery brings back its database, with the update that
/// the user has just undone. It must not start again by itself.
#[tokio::test]
async fn restart_takes_back_what_did_not_begin() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let cookie = admin.cookie.clone();
    let (id, key) = ready(&server, &admin, &fake).await;
    snapshot_task(&fake, json!({ "status": "running" }));
    let number = install(&admin, id, true).await;
    wait(&server, number, "running").await;
    snapshot_task(&fake, ended("OK"));
    let server = server.restart().await;
    let done = wait(&server, number, "done").await;
    assert_eq!(how(&done), ("failed", "withdrawn"));
    known(&server, id).await;
    assert_eq!(told(&server, &key).await, "nothing");

    let admin = server.with_cookie(cookie).await;
    let number = install(&admin, id, false).await;
    wait(&server, number, "waiting_for_agent").await;
    let server = server.restart().await;
    let done = wait(&server, number, "done").await;
    assert_eq!(how(&done), ("failed", "withdrawn"));
    known(&server, id).await;
    assert_eq!(told(&server, &key).await, "nothing");
}

#[tokio::test]
async fn restart_goes_on() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    let number = install(&admin, id, false).await;
    assert_eq!(told(&server, &key).await, format!("update {number} apt"));
    let server = server.restart().await;
    wait(&server, number, "running").await;
    known(&server, id).await;
    assert_eq!(told(&server, &key).await, "nothing");
    assert_eq!(result(&server, &key, number, GOOD).await, 204);
    assert_eq!(how(&wait(&server, number, "done").await), ("ok", ""));
}

/// A guest that hangs in the middle would be out of reach until the agent is given up.
#[tokio::test]
async fn hung_guest_can_be_stopped() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    let number = install(&admin, id, false).await;
    assert_eq!(told(&server, &key).await, format!("update {number} apt"));
    let upid = UPID.replace("vzsnapshot", "vzstop");
    fake.respond("POST", &format!("{LXC}/102/status/stop"), 200, json!(upid));
    let path = format!("/nodes/node-a/tasks/{upid}/status");
    fake.respond("GET", &path, 200, ended("OK"));
    let path = format!("/api/nodes/{id}/guests/102/stop");
    let (status, body) = admin.send(Method::POST, &path, json!({})).await;
    assert_eq!(status, 202, "{body}");
    let off = json!([{ "vmid": 102, "name": "guest-102", "status": "stopped", "uptime": 0 }]);
    fake.respond("GET", LXC, 200, off);
    let done = wait(&server, number, "done").await;
    assert_eq!(how(&done), ("unknown", "guest_stopped"));
    // It is on again, and its agent says how it went.
    assert_eq!(
        result(&server, &key, number, "outcome\tinterrupted\n\n").await,
        204
    );
    assert_eq!(
        how(&job(&server, number)),
        ("unknown", "update_interrupted")
    );
}

#[tokio::test]
async fn guest_is_busy() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    let number = install(&admin, id, false).await;
    for given in [false, true] {
        let code = |body: &Value| body["error"]["code"].as_str().unwrap().to_owned();
        let (status, body) = ask_install(&admin, id, "apt", false).await;
        assert_eq!((status, code(&body).as_str()), (409, "guest_busy"));
        let guest = format!("/api/nodes/{id}/guests/102");
        for action in ["reboot", "stop", "snapshots/x1/rollback"] {
            if given && action == "stop" {
                continue;
            }
            let path = format!("{guest}/{action}");
            let (status, body) = admin.send(Method::POST, &path, json!({})).await;
            assert_eq!((status, code(&body).as_str()), (409, "guest_busy"));
        }
        let agent = format!("{guest}/agent");
        let (status, _) = admin.send(Method::DELETE, &agent, Value::Null).await;
        assert_eq!(status, 409);
        for action in ["shutdown", "reboot"] {
            let path = format!("/api/nodes/{id}/{action}");
            let (status, body) = admin.send(Method::POST, &path, Value::Null).await;
            assert_eq!((status, code(&body).as_str()), (409, "guest_updating"));
        }
        if !given {
            told(&server, &key).await;
        }
    }
    result(&server, &key, number, GOOD).await;
    wait(&server, number, "done").await;
    let path = format!("/api/nodes/{id}/shutdown");
    fake.respond("POST", "/nodes/node-a/status", 200, Value::Null);
    let (status, _) = admin.send(Method::POST, &path, Value::Null).await;
    assert_eq!(status, 202);
}

#[tokio::test]
async fn not_allowed() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    let refused = async |source: &str| {
        let (status, body) = ask_install(&admin, id, source, false).await;
        (
            status,
            body["error"]["code"].as_str().unwrap_or("").to_owned(),
        )
    };
    let no = (409, "update_not_allowed".to_owned());
    assert_eq!(refused("pihole").await, no);
    assert_eq!(refused("other").await, no);
    report(
        &server,
        &key,
        &REPORT.replace("updates\tyes", "updates\tno"),
    )
    .await;
    assert_eq!(refused("apt").await, no);
    report(&server, &key, REPORT).await;
    let off = json!([{ "vmid": 102, "name": "guest-102", "status": "stopped", "uptime": 0 }]);
    fake.respond("GET", LXC, 200, off);
    assert_eq!(refused("apt").await, (409, "not_running".to_owned()));
    fake.stop();
    admin
        .wait_for(id, |node| node["view"]["state"] != "online")
        .await;
    assert_eq!(refused("apt").await, (409, "node_off".to_owned()));
    assert!(server.state.jobs.snapshot().is_empty());
}

#[tokio::test]
async fn results_have_reasons() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, key) = ready(&server, &admin, &fake).await;
    let cases = [
        (
            "outcome\tgood\nkept\t/etc/a.dpkg-dist\nkept\t/etc/<b>\n\n",
            "warning",
            "files_kept",
        ),
        (
            "outcome\tbad\nreason\tnot_verified\nmessage\tstill old\n\nx",
            "failed",
            "not_verified",
        ),
        (
            "outcome\tbad\nreason\tservice_missing\n\n",
            "failed",
            "service_missing",
        ),
        (
            "outcome\tbad\nreason\tnot_allowed\n\n",
            "failed",
            "not_allowed",
        ),
        (
            "outcome\tbad\nreason\tsomething\n\n",
            "failed",
            "not_verified",
        ),
        ("outcome\tinterrupted\n\n", "unknown", "update_interrupted"),
        ("nothing that we know", "unknown", "update_interrupted"),
    ];
    for (text, outcome, reason) in cases {
        let number = install(&admin, id, false).await;
        assert_eq!(told(&server, &key).await, format!("update {number} apt"));
        // Another number is not of this update.
        assert_eq!(result(&server, &key, number + 1, GOOD).await, 204);
        assert_eq!(result(&server, &key, number, text).await, 204);
        let done = wait(&server, number, "done").await;
        assert_eq!(how(&done), (outcome, reason), "{text}");
        if reason == "files_kept" {
            let kept = json!(["/etc/a.dpkg-dist", "/etc/<b>"]);
            assert_eq!(done["update"]["kept"], kept);
        }
        if text.contains("still old") {
            assert_eq!(done["message"], "still old");
        }
    }
}
