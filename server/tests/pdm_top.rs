//! The busiest guests and nodes in the format of PDM.

mod support;

use serde_json::{Value, json};
use support::client::{Client, Reply, add};
use support::fake_pve::FakePve;
use support::pdm::{check, complete};
use support::{Admin, TestServer};

const TOP: &str = "/resources/top-entities";

fn guest(vmid: u32, cpu: f64) -> Value {
    json!({
        "id": format!("lxc/{vmid}"), "type": "lxc", "vmid": vmid, "node": "node-a",
        "name": format!("guest-{vmid}"), "status": "running", "cpu": cpu, "maxcpu": 2,
        "mem": 1, "maxmem": 2, "disk": 1, "maxdisk": 2, "uptime": 5, "template": 0,
    })
}

/// One point a minute. A hole has only its time.
fn history(points: &[Option<(f64, f64)>]) -> Value {
    let points = points.iter().zip(0..).map(|(point, n)| {
        let time = 1_800_000_000 + n * 60;
        match point {
            Some((cpu, used)) => json!({
                "time": time, "cpu": cpu, "mem": used, "maxmem": 1000.0,
                "memused": used, "memtotal": 1000.0,
            }),
            None => json!({ "time": time }),
        }
    });
    json!(points.collect::<Vec<_>>())
}

async fn one(server: &TestServer, admin: &Admin<'_>) -> (FakePve, i64) {
    let fake = FakePve::start().await;
    complete(&fake, "node-a");
    let node = json!({
        "id": "node/node-a", "type": "node", "node": "node-a", "status": "online", "level": "",
        "cpu": 0.1, "maxcpu": 4, "mem": 1, "maxmem": 2, "uptime": 5,
    });
    // By the values of now the first one is the busiest.
    let all = json!([
        guest(102, 0.9),
        guest(202, 0.1),
        guest(203, 0.5),
        guest(204, 0.5),
        node
    ]);
    fake.respond("GET", "/cluster/resources", 200, all);
    let of = |vmid: u32| format!("/nodes/node-a/lxc/{vmid}/rrddata");
    let first = history(&[Some((0.1, 900.0)), Some((0.1, 900.0)), Some((0.1, 900.0))]);
    fake.respond("GET", &of(102), 200, first);
    let second = history(&[Some((0.5, 100.0)), None, Some((0.25, 100.0))]);
    fake.respond("GET", &of(202), 200, second);
    fake.respond("GET", &of(203), 200, history(&[None, None]));
    fake.respond("GET", &of(204), 500, json!("no such file"));
    let node = history(&[Some((0.2, 500.0))]);
    fake.respond("GET", "/nodes/node-a/rrddata", 200, node);
    let id = add(server, admin, &fake, json!({})).await;
    (fake, id)
}

fn ids(reply: &Reply, list: &str) -> Vec<String> {
    let list = reply.data()[list].as_array().unwrap().iter();
    let id = |one: &Value| one["resource"]["id"].as_str().unwrap().to_owned();
    list.map(id).collect()
}

#[tokio::test]
async fn order_is_by_history() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, _) = one(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let reply = pdm.get(TOP).await;
    // The busiest is the last one, as in PDM. Those without history are not there.
    let guests = ["remote/node-a/guest/102", "remote/node-a/guest/202"];
    assert_eq!(ids(&reply, "guest-cpu"), guests);
    assert_eq!(ids(&reply, "node-cpu"), ["remote/node-a/node/node-a"]);
    assert_eq!(ids(&reply, "node-memory"), ["remote/node-a/node/node-a"]);
    // It was not asked.
    assert!(reply.data().get("guest-memory").is_none());
    let asked = fake.requests().into_iter();
    let mut asked = asked.filter(|one| one.path.ends_with("/202/rrddata"));
    assert_eq!(asked.next().unwrap().query, "timeframe=day&cf=AVERAGE");

    let path = format!("{TOP}?leaderboard-type=guest-memory&leaderboard-type=node-cpu");
    let reply = pdm.get(&path).await;
    check(&format!("GET {TOP}"), &{
        // A point without a value is null in PDM too, and its description has only numbers.
        let mut data = reply.data().clone();
        data["guest-memory"][0]["rrd-data"]["data"] = json!([]);
        data
    });
    let busiest: Vec<_> = guests.into_iter().rev().collect();
    assert_eq!(ids(&reply, "guest-memory"), busiest);
    assert_eq!(reply.data()["guest-cpu"], json!([]));
}

#[tokio::test]
async fn holes_stay_empty() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (_fake, _) = one(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let path =
        format!("{TOP}?timeframe=hour&leaderboard-type=guest-cpu&leaderboard-type=guest-memory");
    let reply = pdm.get(&path).await;
    let series = |data: Value| json!({ "start": 1_800_000_000, "resolution": 60, "data": data });
    let cpu = &reply.data()["guest-cpu"][1];
    assert_eq!(cpu["rrd-data"], series(json!([0.5, null, 0.25])));
    assert_eq!(cpu["remote"], "node-a");
    let memory = &reply.data()["guest-memory"][0];
    assert_eq!(memory["rrd-data"], series(json!([0.1, null, 0.1])));
}

#[tokio::test]
async fn token_sees_only_its_guests() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (fake, id) = one(&server, &admin).await;
    let all = Client::full(&server, &admin).await.pdm();
    assert_eq!(ids(&all.get(TOP).await, "guest-cpu").len(), 2);
    fake.forget_requests();
    let grants = json!([{ "node_id": id, "vmid": 102, "privileges": ["VM.Audit"] }]);
    let some = Client::with(&server, &admin, "some", grants).await.pdm();
    let reply = some.get(TOP).await;
    assert_eq!(ids(&reply, "guest-cpu"), ["remote/node-a/guest/102"]);
    assert_eq!(reply.data()["node-cpu"], json!([]));
    // The history of the first answer was still there.
    let asked = fake.requests();
    assert!(!asked.iter().any(|one| one.path.ends_with("/102/rrddata")));
    assert!(!asked.iter().any(|one| one.path.ends_with("/202/rrddata")));
}

#[tokio::test]
async fn wrong_names() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (_fake, _) = one(&server, &admin).await;
    let pdm = Client::full(&server, &admin).await.pdm();
    for query in [
        "leaderboard-type=guest-net-in",
        "leaderboard-type=storage-usage",
        "leaderboard-type=other",
        "timeframe=minute",
        "view=mine",
    ] {
        let reply = pdm.get(&format!("{TOP}?{query}")).await;
        assert_eq!(reply.status, 400, "{query}");
    }
}
