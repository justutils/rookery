mod support;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};

const JOURNAL: &str = "/nodes/node-a/journal";
const TASKS: &str = "/nodes/node-a/tasks";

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

fn new_node(fake: &FakePve) {
    let status = json!({ "uptime": 9, "pveversion": "pve-manager/9.2.4/abc" });
    fake.respond("GET", "/nodes/node-a/status", 200, status);
    let records = json!([
        { "ty": "cursor", "c": "s=1;i=2" },
        { "t": 1_799_999_880_000_000_i64, "id": "service", "p": 3, "msg": "message" },
        { "ty": "cursor", "c": "s=1;i=9" }
    ]);
    fake.respond("GET", JOURNAL, 200, records);
}

/// The last list that a page asked for. Rookery reads the tasks also for itself.
fn list_query(fake: &FakePve) -> String {
    let requests = fake.requests().into_iter().rev();
    let mut lists = requests.filter(|request| request.path == "/nodes/node-a/tasks");
    let asked = lists.find(|request| request.query.contains("start="));
    asked.unwrap().query
}

fn last_query(fake: &FakePve, path: &str) -> String {
    let requests = fake.requests();
    let last = requests.iter().rfind(|request| request.path == path);
    last.unwrap().query.clone()
}

#[tokio::test]
async fn older_page_uses_the_cursor() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    new_node(&fake);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let url = format!("/api/nodes/{id}/journal");
    let (status, page) = admin.get(&format!("{url}?level=error&service=pve*")).await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["before"], "s=1;i=2");
    assert_eq!(
        (&page["levels"], &page["cut"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(page["entries"][0]["level"], "error");
    let query = "lastentries=500&structured=1&priority=3&service=pve*";
    assert_eq!(last_query(&fake, JOURNAL), query);
    let (status, _) = admin.get(&format!("{url}?before=s%3D1%3Bi%3D2")).await;
    assert_eq!(status, 200);
    let query = "lastentries=500&endcursor=s%3D1%3Bi%3D2&structured=1";
    assert_eq!(last_query(&fake, JOURNAL), query);
    let (status, _) = admin.get(&format!("{url}?since=100&until=200")).await;
    assert_eq!(status, 200);
    assert_eq!(
        last_query(&fake, JOURNAL),
        "since=100&until=200&structured=1"
    );
}

#[tokio::test]
async fn wrong_filters_are_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    new_node(&fake);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    for (query, code) in [
        ("since=1", "log_range"),
        ("since=2&until=1", "log_range"),
        ("since=0&until=604801", "log_range"),
        ("service=a%20b", "log_service"),
        ("service=a%27b", "log_service"),
        ("before=a%27b", "invalid_request"),
    ] {
        let url = format!("/api/nodes/{id}/journal?{query}");
        let (status, body) = admin.get(&url).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (422, &json!(code)),
            "{query}"
        );
    }
    assert!(
        fake.requests()
            .iter()
            .all(|request| request.path != JOURNAL)
    );
}

#[tokio::test]
async fn service_needs_9_2_4() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let url = format!("/api/nodes/{id}/journal");
    let (status, body) = admin.get(&format!("{url}?service=sshd")).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (422, &json!("log_no_service"))
    );
    let (status, page) = admin.get(&format!("{url}?level=error")).await;
    assert_eq!((status, &page["levels"]), (200, &json!(false)));
    assert_eq!(last_query(&fake, JOURNAL), "lastentries=500");
}

#[tokio::test]
async fn tasks_of_one_guest() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let url = format!("/api/nodes/{id}/task-list?vmid=102&start=50");
    let (status, tasks) = admin.get(&url).await;
    assert_eq!((status, tasks.as_array().unwrap().is_empty()), (200, false));
    assert_eq!(list_query(&fake), "source=all&limit=50&start=50&vmid=102");
}

#[tokio::test]
async fn text_of_a_task_can_grow() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let upid = "UPID:node-a:0000000A:00000001:6B49D200:vzstart:102:user@pve:";
    let path = format!("{TASKS}/{upid}");
    fake.respond(
        "GET",
        &format!("{path}/status"),
        200,
        json!({ "status": "running" }),
    );
    fake.respond(
        "GET",
        &format!("{path}/log"),
        200,
        json!([{ "n": 4, "t": "fourth" }]),
    );
    let url = format!("/api/nodes/{id}/task-log");
    let (status, text) = admin.get(&format!("{url}?upid={upid}&start=3")).await;
    assert_eq!(
        (status, text),
        (200, json!({ "lines": ["fourth"], "running": true }))
    );
    assert_eq!(
        last_query(&fake, &format!("{path}/log")),
        "start=3&limit=500"
    );
}

#[tokio::test]
async fn silent_task_has_no_lines() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    let upid = "UPID:node-a:0000000A:00000001:6B49D200:vzshutdown:102:user@pve:";
    let path = format!("/nodes/node-a/tasks/{upid}");
    let running = json!({ "status": "running" });
    fake.respond("GET", &format!("{path}/status"), 200, running);
    // Proxmox puts this in place of an empty log. The first real line has the same number.
    let nothing = json!([{ "n": 1, "t": "no content" }]);
    fake.respond("GET", &format!("{path}/log"), 200, nothing);
    let url = format!("/api/nodes/{id}/task-log?upid={upid}&start=0");
    let expected = json!({ "lines": [], "running": true });
    assert_eq!(admin.get(&url).await, (200, expected));
}

#[tokio::test]
async fn foreign_upid_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = online(&admin, &fake).await;
    for upid in ["UPID:node-b:1", "UPID:node-a", "x", "../../version", ""] {
        let url = format!("/api/nodes/{id}/task-log?upid={upid}");
        let (status, body) = admin.get(&url).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (422, &json!("task_not_found")),
            "{upid}"
        );
    }
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "off")
        .await;
    let (status, body) = admin.get(&format!("/api/nodes/{id}/journal")).await;
    assert_eq!(
        (status, body["error"]["code"].clone()),
        (409, Value::from("node_off"))
    );
}
