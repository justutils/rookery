mod support;

use support::TestServer;

#[tokio::test]
async fn serves_https() {
    let server = TestServer::start().await;

    let health = server.get("/api/health").await;
    assert_eq!(health.status(), 200);
    assert_eq!(health.headers()["x-frame-options"], "DENY");
    assert_eq!(health.headers()["x-content-type-options"], "nosniff");
    assert_eq!(
        health.headers()["content-security-policy"],
        "default-src 'self'"
    );
    assert_eq!(health.text().await.unwrap(), r#"{"ok":true}"#);

    let page = server.get("/").await;
    assert_eq!(page.status(), 200);
    assert!(page.text().await.unwrap().contains(r#"<div id="app">"#));
}

#[tokio::test]
async fn unknown_api_path_is_not_the_page() {
    let server = TestServer::start().await;
    let response = server.get("/api/nothing").await;
    assert_eq!(response.status(), 404);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_found");
}

#[tokio::test]
async fn certificate_survives_restart() {
    let server = TestServer::start().await;
    let first = server.certificate().await;
    let server = server.restart().await;
    assert_eq!(server.certificate().await, first);
}

#[tokio::test]
async fn missing_key_with_existing_data_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let config = support::config(dir.path());
    drop(rookery::AppState::open(config.clone()).await.unwrap());
    let key = dir.path().join("rookery.key");
    std::fs::remove_file(&key).unwrap();

    let error = rookery::AppState::open(config).await.err().unwrap();

    assert!(error.to_string().contains("rookery.key"), "{error}");
    assert!(!key.exists());
}
