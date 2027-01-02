mod support;

use reqwest::Method;
use serde_json::{Value, json};
use support::client::add;
use support::fake_pve::FakePve;
use support::{Admin, TestServer};

fn widget(id: &str, x: u8, y: u16) -> Value {
    json!({ "id": id, "kind": "server", "title": "", "node": null, "group": null, "style": "auto", "hidden": [], "metric": "cpu",
            "range": "hour", "level": "warning", "x": x, "y": y, "w": 4, "h": 2 })
}

async fn save(admin: &Admin<'_>, revision: u64, widgets: Value) -> (u16, Value) {
    let body = json!({ "revision": revision, "widgets": widgets });
    admin.send(Method::PUT, "/api/dashboard", body).await
}

#[tokio::test]
async fn first_dashboard_is_empty() {
    let server = TestServer::start().await;
    assert_eq!(server.get("/api/dashboard").await.status(), 401);
    let admin = server.set_up().await;
    let empty = json!({ "revision": 0, "widgets": null });
    assert_eq!(admin.get("/api/dashboard").await, (200, empty));
}

#[tokio::test]
async fn layout_survives_a_restart() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let cookie = admin.cookie.clone();
    let widgets = json!([widget("a", 0, 0), widget("b", 4, 0)]);
    let saved = json!({ "revision": 1, "widgets": widgets });
    assert_eq!(save(&admin, 0, widgets).await, (200, saved.clone()));
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    assert_eq!(admin.get("/api/dashboard").await, (200, saved));
}

#[tokio::test]
async fn second_editor_is_refused() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let first = json!([widget("a", 0, 0)]);
    assert_eq!(save(&admin, 0, first.clone()).await.0, 200);
    let (status, body) = save(&admin, 0, json!([])).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("changed_elsewhere"))
    );
    assert_eq!(admin.get("/api/dashboard").await.1["widgets"], first);
    assert_eq!(save(&admin, 1, json!([])).await.0, 200);
}

#[tokio::test]
async fn wrong_layouts_are_refused() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let with = |name: &str, value: Value| {
        let mut widget = widget("a", 0, 0);
        widget[name] = value;
        json!([widget])
    };
    let many: Vec<_> = (0..61)
        .map(|i| widget(&format!("w{i}"), 0, i * 2))
        .collect();
    for (why, widgets) in [
        ("overlap", json!([widget("a", 0, 0), widget("b", 3, 1)])),
        ("too many", json!(many)),
        ("same id", json!([widget("a", 0, 0), widget("a", 4, 0)])),
        ("hidden twice", with("hidden", json!(["cpu", "cpu"]))),
        ("too far right", with("x", json!(9))),
        ("too narrow", with("w", json!(1))),
        ("no height", with("h", json!(0))),
        ("too tall", with("h", json!(13))),
        ("too low", with("y", json!(1001))),
        ("long title", with("title", json!("x".repeat(61)))),
        ("group", with("group", json!("a/b"))),
        (
            "a node and a group",
            json!([{ "id": "a", "kind": "log", "title": "", "node": 1, "group": "home",
                     "range": "hour", "level": "warning", "x": 0, "y": 0, "w": 4, "h": 2 }]),
        ),
        ("id", with("id", json!("A b"))),
        ("empty id", with("id", json!(""))),
    ] {
        let (status, body) = save(&admin, 0, widgets).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (422, &json!("invalid_dashboard")),
            "{why}"
        );
    }
}

#[tokio::test]
async fn drawing_is_kept() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut widget = widget("a", 0, 0);
    widget["style"] = json!("rings");
    widget["hidden"] = json!(["network", "guests", "updates", "version"]);
    let widgets = json!([widget]);
    assert_eq!(save(&admin, 0, widgets.clone()).await.0, 200);
    assert_eq!(admin.get("/api/dashboard").await.1["widgets"], widgets);
}

#[tokio::test]
async fn removed_node_takes_its_widgets_away() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let node = add(&server, &admin, &fake, json!({})).await;
    let of = |id: &str, node: Value, x: u8, y: u16| {
        let mut widget = widget(id, x, y);
        widget["node"] = node;
        widget
    };
    let mut log = of("log", json!(node), 4, 0);
    log["kind"] = json!("log");
    let widgets = json!([
        of("own", json!(node), 0, 0),
        log,
        of("other", json!(77), 0, 2),
        of("all", Value::Null, 0, 4),
    ]);
    assert_eq!(save(&admin, 0, widgets).await.0, 200);
    let mut events = admin.events().await;
    events.next_of("dashboard").await.unwrap();
    let path = format!("/api/nodes/{node}");
    let (status, _) = admin.send(Method::DELETE, &path, json!({})).await;
    assert_eq!(status, 204);
    let saved = json!({ "revision": 2, "widgets": [
        of("other", json!(77), 0, 0), of("all", Value::Null, 0, 2),
    ] });
    assert_eq!(events.next_of("dashboard").await.unwrap(), saved);
    assert_eq!(admin.get("/api/dashboard").await, (200, saved));
}

#[tokio::test]
async fn removed_node_does_not_block_saving() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut widget = widget("a", 0, 0);
    widget["node"] = json!(77);
    assert_eq!(save(&admin, 0, json!([widget])).await.0, 200);
}

#[tokio::test]
async fn other_pages_are_told() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    let first = events.next_of("dashboard").await.unwrap();
    assert_eq!(first["revision"], 0);
    save(&admin, 0, json!([widget("a", 0, 0)])).await;
    let second = events.next_of("dashboard").await.unwrap();
    assert_eq!(
        (&second["revision"], &second["widgets"][0]["id"]),
        (&json!(1), &json!("a"))
    );
}

#[tokio::test]
async fn saving_needs_csrf() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let request = server
        .http
        .put(server.url("/api/dashboard"))
        .header("cookie", &admin.cookie)
        .header("origin", server.origin())
        .json(&json!({ "revision": 0, "widgets": [] }));
    assert_eq!(request.send().await.unwrap().status(), 403);
}
