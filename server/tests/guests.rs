mod support;

use std::time::Duration;

use reqwest::Method;
use rusqlite::Connection;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, PASSWORD, TestServer, downgrade, node_input};

const LXC: &str = "/nodes/node-a/lxc";
const CONFIG: &str = "/nodes/node-a/lxc/102/config";

async fn add(admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    body["node"]["id"].as_i64().unwrap()
}

fn guest(server: &TestServer, id: i64, vmid: u32) -> Value {
    let all = json!(server.state.guests.snapshot());
    let nodes = all.as_array().unwrap().iter();
    let mut guests = nodes
        .filter(|node| node["node_id"] == id)
        .flat_map(|node| node["guests"].as_array().unwrap());
    let found = guests.find(|guest| guest["status"]["vmid"] == vmid);
    found.cloned().unwrap_or_default()
}

async fn wait(server: &TestServer, id: i64, vmid: u32, wanted: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..500 {
        last = guest(server, id, vmid);
        if wanted(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("still {last}");
}

fn is(state: &'static str) -> impl Fn(&Value) -> bool {
    move |guest| guest["state"] == state
}

fn container(vmid: u32, name: &str, status: &str) -> Value {
    json!([{ "vmid": vmid, "name": name, "status": status, "uptime": 5 }])
}

async fn choose(admin: &Admin<'_>, id: i64, vmid: u32, mode: &str, labels: Value) {
    let path = format!("/api/nodes/{id}/guests/{vmid}");
    let labels = labels.as_array().unwrap().iter();
    let chosen: serde_json::Map<_, _> = labels
        .map(|label| (label.as_str().unwrap().to_owned(), json!(true)))
        .collect();
    let body = json!({ "mode": mode, "chosen": chosen });
    let (status, body) = admin.send(Method::PUT, &path, body).await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn guests_have_state_and_addresses() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    let id = add(&admin, &fake).await;
    let found = wait(&server, id, 102, |guest| {
        guest["networks"][0]["addresses"][0]["seen"].is_number()
    });
    let found = found.await;
    assert_eq!(
        (&found["state"], &found["mode"]),
        (&json!("running"), &json!("on_demand"))
    );
    assert_eq!(found["networks"][0]["mac"], "02:00:00:00:01:02");
    let address = &found["networks"][0]["addresses"][0];
    assert_eq!(address["ip"], "192.0.2.20");
    assert_eq!(address["fixed"], true);
    assert_eq!(guest(&server, id, 900)["status"]["template"], true);
    let event = events.next_of("guests").await.unwrap();
    assert_eq!(event["node_id"], id);
}

#[tokio::test]
async fn node_off_raises_no_guest_alarm() {
    let (server, mut fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, is("running")).await;
    choose(&admin, id, 102, "always", json!([])).await;
    fake.stop();
    wait(&server, id, 102, is("unknown")).await;
    fake.respond("GET", LXC, 200, container(102, "guest-102", "stopped"));
    fake.resume().await;
    wait(&server, id, 102, is("alarm")).await;
}

#[tokio::test]
async fn node_that_stops_its_guests_raises_no_alarm() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, is("running")).await;
    choose(&admin, id, 102, "always", json!([])).await;
    // During a shutdown from outside Rookery, the node answers until its guests are off.
    let mut stopping = json!([{
        "upid": "UPID:x", "type": "stopall", "user": "root@pam", "starttime": 1_799_999_990,
    }]);
    let tasks = "/nodes/node-a/tasks";
    fake.respond("GET", tasks, 200, stopping.clone());
    fake.respond("GET", LXC, 200, container(102, "guest-102", "stopped"));
    wait(&server, id, 102, is("stopped")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(guest(&server, id, 102)["state"], "stopped");
    // It ended, and the node is still there.
    stopping[0]["endtime"] = json!(1_799_999_999);
    stopping[0]["status"] = json!("OK");
    fake.respond("GET", tasks, 200, stopping);
    wait(&server, id, 102, is("alarm")).await;
}

#[tokio::test]
async fn guests_that_start_with_the_node_are_no_alarm() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    fake.respond("GET", "/nodes/node-a/status", 200, json!({ "uptime": 60 }));
    fake.respond("GET", LXC, 200, container(102, "guest-102", "stopped"));
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, is("stopped")).await;
    choose(&admin, id, 102, "always", json!([])).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(guest(&server, id, 102)["state"], "stopped");
    fake.respond("GET", "/nodes/node-a/status", 200, json!({ "uptime": 600 }));
    wait(&server, id, 102, is("alarm")).await;
}

#[tokio::test]
async fn backup_that_stops_a_guest_is_no_alarm() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let mut list = container(102, "guest-102", "stopped");
    list[0]["lock"] = json!("backup");
    fake.respond("GET", LXC, 200, list);
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, is("stopped")).await;
    choose(&admin, id, 102, "always", json!([])).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(guest(&server, id, 102)["state"], "stopped");
}

#[tokio::test]
async fn choices_survive_a_restart() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, |guest| {
        guest["networks"][0]["addresses"][0]["seen"].is_number()
    })
    .await;
    choose(&admin, id, 102, "always", json!(["dns", "dhcp", "dns"])).await;
    fake.stop();
    wait(&server, id, 102, is("unknown")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let server = server.restart().await;
    let found = wait(&server, id, 102, is("unknown")).await;
    assert_eq!(found["mode"], "always");
    assert_eq!(found["labels"], json!(["dns", "dhcp"]));
    assert_eq!(found["networks"][0]["addresses"][0]["ip"], "192.0.2.20");
    assert_eq!(server.state.guests.snapshot()[0].at, Some(1_800_000_000));
}

#[tokio::test]
async fn choices_survive_an_unknown_reading() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, Value::is_object).await;
    choose(&admin, id, 102, "always", json!(["dns"])).await;
    // As another version could write it. The node is off, so nothing replaces it.
    fake.stop();
    wait(&server, id, 102, is("unknown")).await;
    let connection = Connection::open(server.dir.path().join("rookery.db")).unwrap();
    connection
        .execute("UPDATE guests SET last = '{\"new\":1}'", [])
        .unwrap();
    drop(connection);
    let mut fake = fake;
    let server = server.restart().await;
    fake.resume().await;
    let found = wait(&server, id, 102, Value::is_object).await;
    assert_eq!(
        (&found["mode"], &found["labels"]),
        (&json!("always"), &json!(["dns"]))
    );
    // And they are saved again.
    let connection = Connection::open(server.dir.path().join("rookery.db")).unwrap();
    let saved = || {
        let sql = "SELECT last FROM guests WHERE vmid = 102";
        let last: String = connection.query_row(sql, [], |row| row.get(0)).unwrap();
        last != "{\"new\":1}"
    };
    support::client::until(saved).await;
    drop(connection);
    fake.stop();
    let server = server.restart().await;
    let found = wait(&server, id, 102, Value::is_object).await;
    assert_eq!(found["mode"], "always");
}

#[tokio::test]
async fn guests_come_at_once_with_their_node() {
    support::POLL.set(Duration::from_secs(4));
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let address = |guest: &Value| guest["networks"][0]["addresses"][0]["seen"].is_number();
    let found = wait(&server, id, 102, address);
    let quick = tokio::time::timeout(Duration::from_secs(2), found).await;
    assert!(quick.is_ok(), "they came with the next reading");
}

#[tokio::test]
async fn reused_id_starts_from_zero() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, |guest| guest["networks"][0].is_object()).await;
    choose(&admin, id, 102, "always", json!(["dns"])).await;
    // It is deleted: it leaves the page.
    fake.respond("GET", LXC, 200, json!([]));
    wait(&server, id, 102, Value::is_null).await;
    let config = json!({ "net0": "name=eth0,hwaddr=02:00:00:00:00:99,ip=dhcp" });
    fake.respond("GET", CONFIG, 200, config);
    fake.respond("GET", LXC, 200, container(102, "another", "running"));
    let found = wait(&server, id, 102, Value::is_object).await;
    assert_eq!(found["mode"], "on_demand");
    assert_eq!(found["labels"], json!([]));
}

#[tokio::test]
async fn renamed_guest_keeps_its_choices() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, |guest| guest["networks"][0].is_object()).await;
    choose(&admin, id, 102, "always", json!([])).await;
    fake.respond("GET", LXC, 200, container(102, "renamed", "running"));
    let renamed = |guest: &Value| guest["status"]["name"] == "renamed";
    let found = wait(&server, id, 102, renamed).await;
    assert_eq!(found["mode"], "always");
}

#[tokio::test]
async fn lost_privilege_keeps_the_choices() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, is("running")).await;
    choose(&admin, id, 102, "always", json!([])).await;
    // Proxmox leaves out what the token cannot see, with no error.
    fake.respond("GET", LXC, 200, json!([]));
    wait(&server, id, 102, Value::is_null).await;
    fake.respond("GET", LXC, 200, container(102, "guest-102", "running"));
    let found = wait(&server, id, 102, Value::is_object).await;
    assert_eq!(found["mode"], "always");
    // A list that fails changes nothing.
    fake.respond("GET", LXC, 500, json!("no"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(guest(&server, id, 102)["state"], "running");
}

#[tokio::test]
async fn addresses_are_read_two_at_a_time() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let slow = Duration::from_secs(5);
    let ids = 201..=206;
    let list: Vec<_> = ids
        .clone()
        .map(|vmid| json!({ "vmid": vmid, "name": "x", "status": "running", "uptime": 9 }))
        .collect();
    for vmid in ids {
        let path = format!("{LXC}/{vmid}");
        fake.respond("GET", &format!("{path}/config"), 200, json!({}));
        fake.respond_after(slow, "GET", &format!("{path}/interfaces"), 200, json!([]));
    }
    fake.respond("GET", LXC, 200, json!(list));
    fake.respond("GET", "/nodes/node-a/qemu", 200, json!([]));
    let id = add(&admin, &fake).await;
    wait(&server, id, 201, Value::is_object).await;
    let asked = || {
        let asked = fake.requests().into_iter();
        asked
            .filter(|one| one.path.ends_with("/interfaces"))
            .count()
    };
    for _ in 0..300 {
        if asked() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // No third one comes while these two wait.
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(asked(), 2);
}

#[tokio::test]
async fn hanging_agent_does_not_stop_the_list() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let agent = "/nodes/node-a/qemu/101/agent/network-get-interfaces";
    fake.respond_after(Duration::from_secs(20), "GET", agent, 200, json!({}));
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, is("running")).await;
    fake.respond("GET", LXC, 200, container(102, "guest-102", "stopped"));
    wait(&server, id, 102, is("stopped")).await;
}

#[tokio::test]
async fn missing_addresses_have_a_reason() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let agent = "/nodes/node-a/qemu/101/agent/network-get-interfaces";
    let config = "/nodes/node-a/qemu/101/config";
    let card = "virtio=02:00:00:00:01:01";
    let id = add(&admin, &fake).await;
    let path = format!("/api/nodes/{id}/guests/101");
    wait(&server, id, 101, is("running")).await;
    // A card that was never seen before each time, so no old address is left.
    for (number, (agent_on, status, wanted)) in [
        ("0", 200, "no_agent"),
        ("1", 500, "agent_silent"),
        ("1", 403, "missing_privilege"),
    ]
    .into_iter()
    .enumerate()
    {
        let net0 = card.replace("01:01", &format!("0{number}:77"));
        let answer = json!({ "name": "guest-101", "agent": agent_on, "net0": net0 });
        fake.respond("GET", config, 200, answer);
        fake.respond("GET", agent, status, json!("no"));
        // Opening the page reads the addresses at once.
        let (code, found) = admin.get(&path).await;
        assert_eq!(code, 200);
        assert_eq!(found["address_problem"], wanted);
        assert_eq!(found["networks"][0]["mac"], net0.replace("virtio=", ""));
    }
}

/// The list has the name in use, and the configuration the one after the restart.
#[tokio::test]
async fn guest_with_a_name_that_waits_for_a_restart_has_addresses() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let path = "/nodes/node-a/lxc/102/config";
    let config = |name: &str| json!({ "hostname": name, "net0": "name=eth0,hwaddr=02:00:00:00:01:77,ip=192.0.2.77/24" });
    fake.respond("GET", path, 200, config("new-name"));
    fake.respond(
        "GET",
        &format!("{path}?current=1"),
        200,
        config("guest-102"),
    );
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, |guest| {
        guest["networks"][0]["mac"] == "02:00:00:00:01:77"
    })
    .await;
}

#[tokio::test]
async fn unknown_guest_is_not_found() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, Value::is_object).await;
    for path in [
        format!("/api/nodes/{id}/guests/999"),
        "/api/nodes/99/guests/102".to_owned(),
    ] {
        let (status, body) = admin.get(&path).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (404, &json!("guest_not_found"))
        );
        let body = json!({ "mode": "always", "chosen": {} });
        assert_eq!(admin.send(Method::PUT, &path, body).await.0, 404);
    }
}

#[tokio::test]
async fn old_readings_still_load() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    wait(&server, id, 102, Value::is_object).await;
    fake.stop();
    wait(&server, id, 102, is("unknown")).await;
    let path = server.dir.path().join("rookery.db");
    let old = json!({
        "at": 5, "cpu": 0.5, "cores": 4, "memory_used": 1, "memory_total": 2,
        "root_used": 1, "root_total": 2,
        "slow": {
            "storages_at": 5, "guests_at": 5, "net_at": 5, "storages": [],
            "guests": [{ "vmid": 1, "name": "x", "kind": "vm", "running": true }],
            "net_in": 1.0, "net_out": 2.0,
        },
    });
    // Back to what stage 2 wrote.
    let connection = Connection::open(path).unwrap();
    connection
        .execute("UPDATE readings SET data = ?1", [old.to_string()])
        .unwrap();
    downgrade(&connection, 3);
    drop(connection);
    let server = server.restart().await;
    let mut readings = Vec::new();
    for _ in 0..200 {
        readings = server.state.poller.readings();
        if !readings.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(readings[0].2.as_ref().unwrap().at, 5);
}

async fn configuration(admin: &Admin<'_>, server: &TestServer, id: i64) -> (String, Value) {
    wait(server, id, 102, |guest| !guest.is_null()).await;
    let url = format!("/api/nodes/{id}/guests/102/config");
    let (status, body) = admin.get(&url).await;
    assert_eq!(status, 200, "{body}");
    (url, body)
}

fn saved(fake: &FakePve) -> Vec<String> {
    let requests = fake.requests().into_iter();
    let changes = requests.filter(|request| request.method == "PUT");
    changes.map(|request| request.body).collect()
}

#[tokio::test]
async fn configuration_is_read_and_changed() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let (url, mut found) = configuration(&admin, &server, id).await;
    assert_eq!(found["settings"]["name"], "guest-102");
    assert_eq!(found["settings"]["swap"], 512);
    assert_eq!(found["pending"], json!(["memory", "swap"]));
    assert_eq!(found["sockets"], Value::Null);
    assert_eq!(found["disks"][0]["name"], "rootfs");
    fake.respond("PUT", CONFIG, 200, Value::Null);
    let (status, _) = admin.send(Method::PUT, &url, found.clone()).await;
    assert_eq!((status, saved(&fake).len()), (200, 0));
    found["settings"]["memory"] = json!(1024);
    found["settings"]["cores"] = Value::Null;
    let (status, body) = admin.send(Method::PUT, &url, found.clone()).await;
    assert_eq!(status, 200, "{body}");
    let digest = "0".repeat(40);
    let expected = format!("memory=1024&delete=cores&digest={digest}");
    assert_eq!(saved(&fake), [expected]);
    found["settings"]["name"] = json!("not a name");
    let (status, body) = admin.send(Method::PUT, &url, found).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (422, &json!("guest_name"))
    );
}

#[tokio::test]
async fn changed_elsewhere_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let (url, mut found) = configuration(&admin, &server, id).await;
    found["settings"]["memory"] = json!(1024);
    let good = found["digest"].clone();
    found["digest"] = json!("1".repeat(40));
    let changed = (409, json!("config_changed"));
    let (status, body) = admin.send(Method::PUT, &url, found.clone()).await;
    assert_eq!((status, body["error"]["code"].clone()), changed);
    assert!(saved(&fake).is_empty());
    // It can also change between the check and the request.
    let text = "detected modified configuration - file changed by other user? Try again.";
    fake.respond("PUT", CONFIG, 500, json!(text));
    found["digest"] = good;
    let (status, body) = admin.send(Method::PUT, &url, found).await;
    assert_eq!((status, body["error"]["code"].clone()), changed);
}

#[tokio::test]
async fn waiting_change_can_be_cancelled() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let (url, found) = configuration(&admin, &server, id).await;
    fake.respond("PUT", CONFIG, 200, Value::Null);
    let url = format!("{url}/revert");
    let body = json!({ "digest": found["digest"], "field": "memory" });
    let (status, answer) = admin.send(Method::POST, &url, body.clone()).await;
    assert_eq!((status, &answer["digest"]), (200, &found["digest"]));
    let expected = format!("revert=memory&digest={}", "0".repeat(40));
    assert_eq!(saved(&fake), [expected]);
    // This one waits for nothing.
    let cores = json!({ "digest": found["digest"], "field": "cores" });
    assert_eq!(admin.send(Method::POST, &url, cores).await.0, 200);
    // Only the options that Rookery shows.
    let other = json!({ "digest": found["digest"], "field": "net0" });
    assert_eq!(admin.send(Method::POST, &url, other).await.0, 422);
    let old = json!({ "digest": "1".repeat(40), "field": "memory" });
    let (status, answer) = admin.send(Method::POST, &url, old).await;
    assert_eq!(
        (status, &answer["error"]["code"]),
        (409, &json!("config_changed"))
    );
    assert_eq!(saved(&fake).len(), 1);
}

const DELETED: &str = "UPID:node-a:0000000A:00000001:6B49D200:vzdestroy:102:user@pve!panel:";

/// Container 102 is off, and can be deleted.
async fn deletable(admin: &Admin<'_>, server: &TestServer, fake: &FakePve) -> i64 {
    fake.respond("GET", LXC, 200, container(102, "guest-102", "stopped"));
    fake.respond("DELETE", &format!("{LXC}/102"), 200, json!(DELETED));
    let done = json!({ "status": "stopped", "exitstatus": "OK" });
    let path = format!("/nodes/node-a/tasks/{DELETED}/status");
    fake.respond("GET", &path, 200, done);
    let id = add(admin, fake).await;
    wait(server, id, 102, |guest| guest["networks"][0].is_object()).await;
    id
}

async fn delete(admin: &Admin<'_>, id: i64, identity: &Value) -> (u16, Value) {
    let body = json!({ "name": "guest-102", "identity": identity, "purge": true });
    let path = format!("/api/nodes/{id}/guests/102");
    admin.send(Method::DELETE, &path, body).await
}

/// Time for a test to change the answers before a task is known.
const SLOW: Duration = Duration::from_millis(100);

/// Waits for the end of the last job, and gives what Proxmox wrote.
async fn ended(server: &TestServer) -> String {
    for _ in 0..500 {
        let jobs = server.state.jobs.snapshot();
        if let Some(job) = jobs.last().filter(|job| job.ended.is_some()) {
            return job.message.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it did not end");
}

fn deletions(fake: &FakePve) -> Vec<String> {
    let requests = fake.requests().into_iter();
    let deletions = requests.filter(|request| request.method == "DELETE");
    deletions.map(|request| request.query).collect()
}

#[tokio::test]
async fn deletion_checks_with_the_node() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let old = json!({
        "hostname": "guest-102", "meta": "ctime=1800000000,create-pve=9.1.2",
        "net0": "name=eth0,hwaddr=02:00:00:00:01:02,ip=dhcp",
    });
    fake.respond("GET", CONFIG, 200, old.clone());
    let id = deletable(&admin, &server, &fake).await;
    let identity = guest(&server, id, 102)["identity"].clone();
    // The same name, made again a moment ago.
    let mut new = old;
    new["meta"] = json!("ctime=1800000900,create-pve=9.1.2");
    fake.respond("GET", CONFIG, 200, new);
    let (status, body) = delete(&admin, id, &identity).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("guest_replaced"))
    );
    for nobody in [json!(""), json!("0"), json!("x")] {
        let (_, body) = delete(&admin, id, &nobody).await;
        assert_eq!(body["error"]["code"], "guest_replaced");
    }
    assert!(deletions(&fake).is_empty());
    let identity = guest(&server, id, 102)["identity"].clone();
    assert_eq!(delete(&admin, id, &identity).await.0, 202);
}

#[tokio::test]
async fn deletion_forgets_links_and_choices() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = deletable(&admin, &server, &fake).await;
    choose(&admin, id, 102, "always", json!(["dns"])).await;
    let old = guest(&server, id, 102)["identity"].clone();
    fake.respond_after(SLOW, "DELETE", &format!("{LXC}/102"), 200, json!(DELETED));
    assert_eq!(delete(&admin, id, &old).await.0, 202);
    fake.respond("GET", LXC, 200, json!([]));
    ended(&server).await;
    assert_eq!(deletions(&fake), ["purge=1"]);
    // The next one has the same name and the same card.
    fake.respond("GET", LXC, 200, container(102, "guest-102", "running"));
    let found = wait(&server, id, 102, Value::is_object).await;
    assert_eq!(
        (&found["mode"], &found["labels"]),
        (&json!("on_demand"), &json!([]))
    );
    assert_ne!(found["identity"], old);
}

#[tokio::test]
async fn deletion_ends_the_permissions_of_tokens() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = deletable(&admin, &server, &fake).await;
    let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.Audit"] }]);
    let token =
        json!({ "name": "mine", "expires_at": null, "grants": grants, "password": PASSWORD });
    let (status, body) = admin.send(Method::POST, "/api/tokens", token).await;
    assert_eq!(status, 201, "{body}");
    let identity = guest(&server, id, 102)["identity"].clone();
    fake.respond_after(SLOW, "DELETE", &format!("{LXC}/102"), 200, json!(DELETED));
    delete(&admin, id, &identity).await;
    fake.respond("GET", LXC, 200, json!([]));
    ended(&server).await;
    fake.respond("GET", LXC, 200, container(102, "guest-102", "running"));
    wait(&server, id, 102, Value::is_object).await;
    let (_, list) = admin.get("/api/tokens").await;
    assert_eq!(list["tokens"][0]["grants"][0]["ended"], true);
}

#[tokio::test]
async fn protected_guest_shows_the_words_of_proxmox() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = deletable(&admin, &server, &fake).await;
    let text = json!("can't remove CT 102 - protection mode enabled");
    fake.respond("DELETE", &format!("{LXC}/102"), 500, text);
    let identity = guest(&server, id, 102)["identity"].clone();
    let (_, job) = delete(&admin, id, &identity).await;
    assert_eq!(job["action"], "delete");
    let message = ended(&server).await;
    assert!(message.contains("protection mode enabled"), "{message}");
    assert!(guest(&server, id, 102).is_object());
}

const CARD: &str =
    "name=eth0,bridge=vmbr0,firewall=1,hwaddr=02:00:00:00:01:02,ip=dhcp,mtu=1400,type=veth";

async fn with_hardware(admin: &Admin<'_>, server: &TestServer, fake: &FakePve) -> (i64, Value) {
    let config = json!({
        "hostname": "guest-102", "net0": CARD, "digest": "one",
        "rootfs": "local-lvm:vm-102-disk-0,size=8G", "mp0": "tank:subvol-1,mp=/data,size=1G",
    });
    fake.respond("GET", CONFIG, 200, config);
    let pending = format!("{LXC}/102/pending");
    fake.respond(
        "GET",
        &pending,
        200,
        json!([{ "key": "mp1", "pending": "tank:5,mp=/x" }]),
    );
    let id = add(admin, fake).await;
    let (_, found) = configuration(admin, server, id).await;
    (id, found)
}

#[tokio::test]
async fn disk_grows() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, found) = with_hardware(&admin, &server, &fake).await;
    assert_eq!(found["disks"][1]["gib"], 8.0);
    let task = "UPID:node-a:0000000A:00000001:6B49D200:resize:102:user@pve!panel:";
    fake.respond("PUT", &format!("{LXC}/102/resize"), 200, json!(task));
    let done = json!({ "status": "stopped", "exitstatus": "OK" });
    fake.respond(
        "GET",
        &format!("/nodes/node-a/tasks/{task}/status"),
        200,
        done,
    );
    let url = format!("/api/nodes/{id}/guests/102/disks/rootfs/grow");
    for (path, gib, digest, code) in [
        (url.clone(), 0, "one", "create_disk"),
        (url.replace("rootfs", "mp7"), 5, "one", "create_disk"),
        (url.clone(), 5, "two", "config_changed"),
    ] {
        let body = json!({ "gib": gib, "digest": digest });
        let (_, body) = admin.send(Method::POST, &path, body).await;
        assert_eq!(body["error"]["code"], code);
    }
    assert!(saved(&fake).is_empty());
    let body = json!({ "gib": 5, "digest": "one" });
    let (status, job) = admin.send(Method::POST, &url, body).await;
    assert_eq!((status, &job["detail"]), (202, &json!("rootfs")));
    assert_eq!(ended(&server).await, "OK");
    assert_eq!(saved(&fake), ["disk=rootfs&size=%2B5G&digest=one"]);
}

#[tokio::test]
async fn container_disk_waits_for_its_answer() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, _) = with_hardware(&admin, &server, &fake).await;
    fake.respond_after(SLOW, "PUT", CONFIG, 200, Value::Null);
    let url = format!("/api/nodes/{id}/guests/102/disks");
    let disk = |mount: &str, digest: &str| json!({ "storage": "tank", "gib": 5, "mount": mount, "backup": true, "digest": digest });
    let (_, body) = admin.send(Method::POST, &url, disk("/data", "one")).await;
    assert_eq!(
        body["error"]["code"], "create_mount",
        "another disk is there"
    );
    let (status, _) = admin.send(Method::POST, &url, disk("/new", "two")).await;
    assert_eq!(status, 409);
    let (status, job) = admin.send(Method::POST, &url, disk("/new", "one")).await;
    assert_eq!((status, &job["step"]), (202, &json!("sending")));
    let (status, _) = admin.send(Method::POST, &url, disk("/other", "one")).await;
    assert_eq!(status, 409, "one at a time");
    ended(&server).await;
    let jobs = json!(server.state.jobs.snapshot());
    assert_eq!(jobs[0]["outcome"], "ok");
    // The free name also looks at what waits for a restart.
    let sent = "mp2=tank%3A5%2Cmp%3D%2Fnew%2Cbackup%3D1&digest=one";
    assert_eq!(saved(&fake), [sent]);
}

#[tokio::test]
async fn network_after_restart_is_said() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (id, found) = with_hardware(&admin, &server, &fake).await;
    let mut card = found["networks"][0].clone();
    assert_eq!(card["v4"], json!({ "type": "dhcp" }));
    fake.respond("PUT", CONFIG, 200, Value::Null);
    let pending = json!([{ "key": "net0", "value": CARD, "pending": "x" }]);
    fake.respond("GET", &format!("{LXC}/102/pending"), 200, pending);
    let url = format!("/api/nodes/{id}/guests/102/networks/net0");
    card["digest"] = json!("two");
    let (status, _) = admin.send(Method::PUT, &url, card.clone()).await;
    assert_eq!(status, 409);
    card["digest"] = json!("one");
    let (_, body) = admin
        .send(Method::PUT, &url.replace("net0", "rootfs"), card.clone())
        .await;
    assert_eq!(body["error"]["code"], "config_changed");
    let (status, _) = admin.send(Method::PUT, &url, card.clone()).await;
    assert_eq!(status, 200);
    assert!(saved(&fake).is_empty(), "nothing changed");
    card["vlan"] = json!(20);
    let (status, body) = admin.send(Method::PUT, &url, card).await;
    assert_eq!((status, &body["pending"]), (200, &json!(["net0"])));
    let sent = &saved(&fake)[0];
    assert!(
        sent.contains("mtu%3D1400") && sent.contains("tag%3D20"),
        "{sent}"
    );
}
