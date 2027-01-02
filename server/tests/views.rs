//! The filters that a page saves with a name.

mod support;

use reqwest::Method;
use serde_json::{Value, json};
use support::{Admin, TestServer};

async fn save(admin: &Admin<'_>, name: &str, page: &str, query: &str) -> (u16, Value) {
    let view = json!({ "name": name, "page": page, "query": query });
    admin.send(Method::POST, "/api/views", view).await
}

#[tokio::test]
async fn view_is_saved_on_every_device() {
    let server = TestServer::start().await;
    assert_eq!(server.get("/api/views").await.status(), 401);
    let admin = server.set_up().await;
    let mut events = admin.events().await;
    assert_eq!(events.next_of("views").await.unwrap(), json!([]));
    let (status, saved) = save(&admin, " Web ", "guests", "tag=web&on=true").await;
    assert_eq!(status, 201, "{saved}");
    let id = saved["id"].as_i64().unwrap();
    let wanted = json!({ "id": id, "name": "Web", "page": "guests", "query": "tag=web&on=true" });
    assert_eq!(saved, wanted);
    assert_eq!(events.next_of("views").await.unwrap(), json!([wanted]));
    assert_eq!(admin.get("/api/views").await, (200, json!([wanted])));

    let path = format!("/api/views/{id}");
    let change = json!({ "name": "Web", "query": "tag=www" });
    assert_eq!(admin.send(Method::PUT, &path, change).await.0, 200);
    let wanted = json!({ "id": id, "name": "Web", "page": "guests", "query": "tag=www" });
    assert_eq!(events.next_of("views").await.unwrap(), json!([wanted]));
    assert_eq!(admin.send(Method::DELETE, &path, json!({})).await.0, 204);
    assert_eq!(events.next_of("views").await.unwrap(), json!([]));
    for method in [Method::PUT, Method::DELETE] {
        let change = json!({ "name": "Web", "query": "" });
        let (status, body) = admin.send(method, &path, change).await;
        assert_eq!((status, &body["error"]["code"]), (404, &json!("no_view")));
    }
}

#[tokio::test]
async fn name_is_unique() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    assert_eq!(save(&admin, "Web", "guests", "tag=web").await.0, 201);
    let (_, other) = save(&admin, "Errors", "logs", "tab=system&level=error").await;
    let (status, body) = save(&admin, "web", "logs", "").await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("view_exists"))
    );
    let path = format!("/api/views/{}", other["id"]);
    let change = json!({ "name": "WEB", "query": "" });
    let (status, body) = admin.send(Method::PUT, &path, change).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("view_exists"))
    );
    assert_eq!(admin.get("/api/views").await.1[0], other);
}

#[tokio::test]
async fn views_have_limits() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let (name, query) = ("x".repeat(41), "x".repeat(501));
    for (name, query) in [
        ("", ""),
        ("  ", ""),
        (&name, ""),
        ("a\nb", ""),
        ("a", &query),
        ("a", "b\nc"),
    ] {
        let (status, body) = save(&admin, name, "guests", query).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (422, &json!("invalid_view")),
            "{name:?} {query:?}"
        );
    }
    assert_eq!(save(&admin, "a", "nodes", "").await.0, 422);
    assert_eq!(
        save(&admin, &"è".repeat(40), "guests", &"x".repeat(500))
            .await
            .0,
        201
    );
    for i in 1..50 {
        assert_eq!(save(&admin, &format!("v{i}"), "guests", "").await.0, 201);
    }
    let (status, body) = save(&admin, "one more", "guests", "").await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("too_many_views"))
    );
}
