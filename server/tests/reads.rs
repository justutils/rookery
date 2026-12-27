mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};

const HISTORY: &str = "/nodes/node-a/rrddata";
const JOURNAL: &str = "/nodes/node-a/journal";

async fn online(admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "online")
        .await;
    id
}

fn count(fake: &FakePve, path: &str, query: &str) -> usize {
    let requests = fake.requests();
    let same = requests
        .iter()
        .filter(|request| request.path == path && request.query.contains(query));
    same.count()
}

#[tokio::test]
async fn two_pages_make_one_call() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    fake.respond_after(Duration::from_millis(100), "GET", HISTORY, 200, json!([]));
    let url = format!("/api/nodes/{id}/history?range=week");
    let (first, second) = tokio::join!(admin.get(&url), admin.get(&url));
    assert_eq!((first.0, second.0), (200, 200));
    assert_eq!(count(&fake, HISTORY, "timeframe=week"), 1);
}

#[tokio::test]
async fn errors_are_not_kept() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let url = format!("/api/nodes/{id}/tasks");
    fake.respond("GET", "/nodes/node-a/tasks", 500, json!("busy"));
    let (status, body) = admin.get(&url).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (502, &json!("proxmox_error"))
    );
    fake.respond("GET", "/nodes/node-a/tasks", 200, json!([]));
    assert_eq!(admin.get(&url).await, (200, json!([])));
}

#[tokio::test]
async fn waiting_requests_share_a_failure() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let url = format!("/api/nodes/{id}/log?level=error");
    let slow = Duration::from_millis(200);
    fake.respond_after(slow, "GET", JOURNAL, 500, json!("busy"));
    let (first, second, third) = tokio::join!(admin.get(&url), admin.get(&url), admin.get(&url));
    assert_eq!((first.0, second.0, third.0), (502, 502, 502));
    assert_eq!(count(&fake, JOURNAL, ""), 1);
}

#[tokio::test]
async fn histories_of_all_nodes_have_the_same_times() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    // It starts in the middle of a slot of six minutes.
    let start = 1_799_913_600_i64 + 120;
    let rows: Vec<_> = (0..1440)
        .map(|minute| json!({ "time": start + minute * 60, "cpu": 0.5 }))
        .collect();
    fake.respond("GET", HISTORY, 200, json!(rows));
    let url = format!("/api/nodes/{id}/history?range=day");
    let (_, body) = admin.get(&url).await;
    let times = body.as_array().unwrap().iter().map(|row| &row["time"]);
    assert!(
        times
            .into_iter()
            .all(|time| time.as_i64().unwrap() % 360 == 0)
    );
}

#[tokio::test]
async fn day_is_reduced_to_240_rows() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let start = 1_799_913_600_i64;
    let rows: Vec<_> = (0..1440)
        .map(|minute| {
            let time = start + minute * 60;
            if (600..660).contains(&minute) {
                json!({ "time": time })
            } else {
                json!({ "time": time, "cpu": minute as f64 / 1440.0 })
            }
        })
        .collect();
    fake.respond("GET", HISTORY, 200, json!(rows));
    let (status, body) = admin
        .get(&format!("/api/nodes/{id}/history?range=day"))
        .await;
    assert_eq!(status, 200);
    let rows = body.as_array().unwrap();
    assert_eq!(rows.len(), 240);
    assert_eq!(rows[0]["time"], start);
    // Six minutes in each row: the average of 0 to 5.
    assert!((rows[0]["cpu"].as_f64().unwrap() - 2.5 / 1440.0).abs() < 1e-9);
    assert_eq!(rows[105]["cpu"], Value::Null);
    assert!(rows[111]["cpu"].is_f64());
}

#[tokio::test]
async fn off_node_is_not_contacted() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    for path in ["history?range=day", "tasks", "log?level=info"] {
        let (status, body) = admin.get(&format!("/api/nodes/{id}/{path}")).await;
        assert_eq!((status, &body["error"]["code"]), (409, &json!("node_off")));
    }
    let (status, _) = admin.get("/api/nodes/99/tasks").await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn reads_need_a_session() {
    let server = TestServer::start().await;
    for path in ["history?range=day", "tasks", "log?level=info"] {
        let response = server.get(&format!("/api/nodes/1/{path}")).await;
        assert_eq!(response.status(), 401);
    }
}

#[tokio::test]
async fn tasks_are_listed() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let (status, body) = admin.get(&format!("/api/nodes/{id}/tasks")).await;
    assert_eq!(status, 200);
    assert_eq!(body[0]["outcome"], "running");
    assert_eq!(body[1]["kind"], "qmstart");
    assert_eq!(body[1]["target"], "101");
}

#[tokio::test]
async fn log_without_privilege_says_so() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let reason = "Permission check failed (/nodes/node-a, Sys.Syslog)";
    fake.respond("GET", JOURNAL, 403, json!(reason));
    let (status, body) = admin.get(&format!("/api/nodes/{id}/log?level=error")).await;
    assert_eq!(status, 403);
    assert_eq!(
        body["error"],
        json!({ "code": "missing_privilege", "message": reason })
    );
}

#[tokio::test]
async fn old_node_has_no_levels() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let (status, body) = admin.get(&format!("/api/nodes/{id}/log?level=error")).await;
    assert_eq!((status, &body["levels"]), (200, &json!(false)));
    assert_eq!(count(&fake, JOURNAL, "structured"), 0);
    // The newest first.
    let first = body["entries"][0]["message"].as_str().unwrap();
    assert!(first.starts_with("Dec 23 22:15:05"), "{first}");
}

#[tokio::test]
async fn new_node_has_levels() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let status = json!({ "uptime": 9, "pveversion": "pve-manager/9.2.4/abc" });
    fake.respond("GET", "/nodes/node-a/status", 200, status);
    let long = "é".repeat(3000);
    let records = json!([
        { "ty": "cursor", "c": "x" },
        { "t": 1_800_000_000_000_000_i64, "id": "old", "p": 3, "msg": "first" },
        { "t": 1_800_000_001_000_000_i64, "id": "new", "p": 2, "msg": long },
        { "ty": "cursor", "c": "y" },
    ]);
    fake.respond("GET", JOURNAL, 200, records);
    let id = online(&admin, &fake).await;
    let (status, body) = admin.get(&format!("/api/nodes/{id}/log?level=error")).await;
    assert_eq!((status, &body["levels"]), (200, &json!(true)));
    assert_eq!(count(&fake, JOURNAL, "priority=3"), 1);
    let entries = body["entries"].as_array().unwrap();
    assert_eq!((entries.len(), &entries[0]["source"]), (2, &json!("new")));
    let message = entries[0]["message"].as_str().unwrap();
    assert_eq!(message.chars().count(), 2001);
    assert!(message.ends_with('…'));
}

#[tokio::test]
async fn unknown_range_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    for path in ["history?range=century", "history", "log?level=debug"] {
        let (status, body) = admin.get(&format!("/api/nodes/{id}/{path}")).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (400, &json!("invalid_request"))
        );
    }
}
