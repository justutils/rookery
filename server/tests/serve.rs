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

    // Only the page of the console can set styles from code, and none can run inline code.
    let console = server.get("/console.html").await;
    assert_eq!(console.status(), 200);
    assert_eq!(
        console.headers()["content-security-policy"],
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:"
    );
    let page = server.get("/").await;
    let policy = &page.headers()["content-security-policy"];
    assert_eq!(policy, "default-src 'self'");
    assert_eq!(page.status(), 200);
    assert!(page.text().await.unwrap().contains(r#"<div id="app">"#));
}

#[tokio::test]
async fn both_http_versions_check_the_origin() {
    use reqwest::Version;

    let server = TestServer::start().await;
    let old = reqwest::Client::builder()
        .no_proxy()
        .http1_only()
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    for (client, version) in [(&server.http, Version::HTTP_2), (&old, Version::HTTP_11)] {
        for (origin, code) in [
            (server.origin(), "wrong_code"),
            ("https://evil.example".to_owned(), "wrong_origin"),
        ] {
            let response = client
                .post(server.url("/api/setup"))
                .header("origin", origin)
                .json(&serde_json::json!({ "code": "x", "password": support::PASSWORD }))
                .send()
                .await
                .unwrap();
            assert_eq!(response.version(), version);
            let body: serde_json::Value = response.json().await.unwrap();
            assert_eq!(body["error"]["code"], code, "{version:?}");
        }
    }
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
