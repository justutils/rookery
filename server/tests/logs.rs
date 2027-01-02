mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};

const JOURNAL: &str = "/nodes/node-a/journal";
const TASKS: &str = "/nodes/node-a/tasks";

async fn online(admin: &Admin<'_>, fake: &FakePve) -> i64 {
    online_as(admin, fake, "Cellar").await
}

async fn online_as(admin: &Admin<'_>, fake: &FakePve, name: &str) -> i64 {
    let mut input = node_input(fake);
    input["name"] = json!(name);
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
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
    list_query_of(fake, "start=")
}

fn list_query_of(fake: &FakePve, part: &str) -> String {
    let requests = fake.requests().into_iter().rev();
    let mut lists = requests.filter(|request| request.path == "/nodes/node-a/tasks");
    let asked = lists.find(|request| request.query.contains(part));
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

fn ended(node: &str, n: i64, status: &str) -> Value {
    let (start, end) = (1_800_000_000 - n * 60, 1_800_000_010 - n * 60);
    let upid = format!("UPID:{node}:{n:08X}:00000001:{start:08X}:vzstart:102:user@pve:");
    json!({ "upid": upid, "type": "vzstart", "id": "102", "user": "user@pve", "node": node,
            "pid": n, "pstart": 1, "starttime": start, "endtime": end, "status": status })
}

async fn two(admin: &Admin<'_>) -> [(FakePve, i64); 2] {
    let (a, b) = tokio::join!(FakePve::start(), FakePve::named("node-b"));
    let list = |node, from: i64| {
        json!(
            (from..from + 80)
                .step_by(2)
                .map(|n| ended(node, n, "OK"))
                .collect::<Vec<_>>()
        )
    };
    a.respond("GET", TASKS, 200, list("node-a", 1));
    b.respond("GET", "/nodes/node-b/tasks", 200, list("node-b", 2));
    let ids = [online(admin, &a).await, online_as(admin, &b, "Attic").await];
    [(a, ids[0]), (b, ids[1])]
}

fn places(body: &Value) -> Vec<(i64, i64)> {
    let tasks = body["tasks"].as_array().unwrap().iter();
    tasks
        .map(|task| {
            (
                task["node_id"].as_i64().unwrap(),
                task["started"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn tasks_of_all_the_nodes_are_one_list() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let [(a, one), (_b, two)] = two(&admin).await;
    let (status, first) = admin.get("/api/tasks").await;
    assert_eq!(
        (status, &first["more"], &first["missing"]),
        (200, &json!(true), &json!([]))
    );
    let (_, second) = admin.get("/api/tasks?start=50").await;
    assert_eq!(second["more"], json!(false));
    let all = [places(&first), places(&second)].concat();
    assert_eq!((places(&first).len(), all.len()), (50, 80));
    assert!(all.is_sorted_by(|a, b| a.1 > b.1));
    assert_eq!((all[0].0, all[1].0), (one, two));

    let (_, body) = admin.get(&format!("/api/tasks?node={two}")).await;
    assert!(places(&body).iter().all(|(node, _)| *node == two));
    let mut input = node_input(&a);
    input["name"] = json!("Cellar");
    input["group"] = json!("home");
    assert_eq!(
        admin
            .send(Method::PUT, &format!("/api/nodes/{one}"), input)
            .await
            .0,
        200
    );
    let (_, body) = admin
        .get("/api/tasks?group=home&vmid=102&errors=true")
        .await;
    assert!(places(&body).iter().all(|(node, _)| *node == one));
    let query = list_query_of(&a, "statusfilter=warning");
    assert!(
        query.contains("vmid=102") && query.contains("statusfilter=warning"),
        "{query}"
    );
    assert_eq!(
        admin.get("/api/tasks?group=nothing").await.1["tasks"],
        json!([])
    );
}

#[tokio::test]
async fn task_without_a_state_runs() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    online(&admin, &fake).await;
    let mut task = ended("node-a", 1, "");
    for name in ["endtime", "status"] {
        task.as_object_mut().unwrap().remove(name);
    }
    fake.respond("GET", TASKS, 200, json!([task]));
    let (_, body) = admin.get("/api/tasks").await;
    assert_eq!(body["tasks"][0]["outcome"], "running");
}

#[tokio::test]
async fn one_node_is_off() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let [(a, one), (b, two)] = two(&admin).await;
    let late = Duration::from_secs(30);
    a.respond_after(late, "GET", TASKS, 200, json!([]));
    let (status, body) = admin.get("/api/tasks").await;
    assert_eq!((status, &body["missing"]), (200, &json!([one])));
    assert_eq!(places(&body).len(), 40);
    b.stop();
    admin
        .wait_for(two, |node| node["view"]["state"] != "online")
        .await;
    let (status, body) = admin.get(&format!("/api/tasks?node={two}")).await;
    assert_eq!((status, &body["error"]["code"]), (409, &json!("node_off")));
    assert_eq!(admin.get("/api/tasks?node=99").await.0, 404);
}

#[tokio::test]
async fn deep_page_is_refused() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let [(_a, one), _b] = two(&admin).await;
    assert_eq!(admin.get("/api/tasks?start=950").await.0, 200);
    let (status, body) = admin.get("/api/tasks?start=951").await;
    assert_eq!((status, &body["error"]["code"]), (400, &json!("deep_page")));
    // One node alone can go further back.
    assert_eq!(
        admin
            .get(&format!("/api/tasks?start=951&node={one}"))
            .await
            .0,
        200
    );
}
