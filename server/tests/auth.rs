mod support;

use reqwest::Method;
use serde_json::{Value, json};
use support::{Admin, PASSWORD, TestServer, cookie};

async fn try_logout(
    admin: &Admin<'_>,
    change: impl FnOnce(&mut reqwest::header::HeaderMap),
) -> u16 {
    let mut request = admin.request(Method::POST, "/api/logout").build().unwrap();
    change(request.headers_mut());
    let client = reqwest::Client::builder()
        .no_proxy()
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    client.execute(request).await.unwrap().status().as_u16()
}

async fn session_status(server: &TestServer, cookie: &str) -> Value {
    let request = server.http.get(server.url("/api/session"));
    let response = request.header("cookie", cookie).send().await.unwrap();
    response.json().await.unwrap()
}

#[tokio::test]
async fn setup_needs_the_logged_code() {
    let server = TestServer::start().await;
    let before = session_status(&server, "").await;
    assert_eq!(
        before,
        json!({ "configured": false, "authenticated": false })
    );
    let code = server.state.auth.setup_code().unwrap();

    let wrong = json!({ "code": "0".repeat(32), "password": PASSWORD });
    assert_eq!(server.post("/api/setup", wrong).await.status(), 403);

    let right = json!({ "code": code, "password": PASSWORD });
    assert_eq!(server.post("/api/setup", right.clone()).await.status(), 204);
    assert_eq!(server.post("/api/setup", right).await.status(), 409);
    assert_eq!(server.state.auth.setup_code(), None);
}

#[tokio::test]
async fn short_password_is_refused() {
    let server = TestServer::start().await;
    let code = server.state.auth.setup_code().unwrap();
    let body = json!({ "code": code, "password": "elevenchars" });
    let response = server.post("/api/setup", body).await;
    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "short_password");
}

#[tokio::test]
async fn login_sets_a_strict_cookie() {
    let server = TestServer::start().await;
    server.set_up().await;
    let response = server
        .post("/api/login", json!({ "password": PASSWORD }))
        .await;
    assert_eq!(response.status(), 204);
    let header = response.headers()["set-cookie"].to_str().unwrap();
    let mut parts: Vec<_> = header.split("; ").collect();
    assert!(parts.remove(0).starts_with("__Host-rookery="));
    parts.sort();
    assert_eq!(
        parts,
        [
            "HttpOnly",
            "Max-Age=34560000",
            "Path=/",
            "SameSite=Strict",
            "Secure"
        ]
    );
    let session = session_status(&server, &cookie(&response)).await;
    assert_eq!(session["authenticated"], true);

    let stored: Vec<u8> = server
        .state
        .db
        .call(|c| Ok(c.query_row("SELECT max(token_hash) FROM sessions", [], |r| r.get(0))?))
        .await
        .unwrap();
    assert!(!header.contains(&hex::encode(stored)));
}

#[tokio::test]
async fn wrong_password_is_refused() {
    let server = TestServer::start().await;
    server.set_up().await;
    let response = server.post("/api/login", json!({ "password": "x" })).await;
    assert_eq!(response.status(), 403);
    assert!(!response.headers().contains_key("set-cookie"));
}

#[tokio::test]
async fn write_without_csrf_is_refused() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let missing = try_logout(&admin, |headers| {
        headers.remove("x-csrf-token");
    });
    assert_eq!(missing.await, 403);
    let wrong = try_logout(&admin, |headers| {
        headers.insert("x-csrf-token", "wrong".parse().unwrap());
    });
    assert_eq!(wrong.await, 403);
}

#[tokio::test]
async fn write_from_other_origin_is_refused() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let other = try_logout(&admin, |headers| {
        headers.insert("origin", "https://evil.example".parse().unwrap());
    });
    assert_eq!(other.await, 403);
    let missing = try_logout(&admin, |headers| {
        headers.remove("origin");
    });
    assert_eq!(missing.await, 403);

    let login = server
        .http
        .post(server.url("/api/login"))
        .header("origin", "https://evil.example")
        .json(&json!({ "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), 403);
}

/// A reverse proxy has another address than Rookery and may not pass on its own.
#[tokio::test]
async fn reverse_proxy_with_another_name_works() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let ask = |name: &'static str, value: &'static str| {
        try_logout(&admin, move |headers| {
            headers.insert("origin", "https://rookery.example".parse().unwrap());
            headers.insert(name, value.parse().unwrap());
        })
    };
    for site in ["cross-site", "same-site", "none"] {
        assert_eq!(ask("sec-fetch-site", site).await, 403, "{site}");
    }
    assert_eq!(ask("x-forwarded-host", "evil.example").await, 403);
    // The browser itself says that the page and the request have the same address.
    assert_eq!(ask("sec-fetch-site", "same-origin").await, 204);
}

#[tokio::test]
async fn browser_that_says_another_site_is_refused() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let other = try_logout(&admin, |headers| {
        headers.insert("sec-fetch-site", "cross-site".parse().unwrap());
    });
    assert_eq!(other.await, 403);
}

#[tokio::test]
async fn reverse_proxy_can_name_its_address() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let named = try_logout(&admin, |headers| {
        headers.insert("origin", "https://rookery.example".parse().unwrap());
        headers.insert("x-forwarded-host", "rookery.example".parse().unwrap());
    });
    assert_eq!(named.await, 204);
}

#[tokio::test]
async fn logout_ends_the_session() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    assert_eq!(try_logout(&admin, |_| ()).await, 204);
    assert_eq!(try_logout(&admin, |_| ()).await, 401);
}

#[tokio::test]
async fn sixth_attempt_is_blocked() {
    let server = TestServer::start().await;
    server.set_up().await;
    let wrong = || server.post("/api/login", json!({ "password": "wrong" }));
    let right = || server.post("/api/login", json!({ "password": PASSWORD }));
    for _ in 0..5 {
        assert_eq!(wrong().await.status(), 403);
    }
    let blocked = right().await;
    assert_eq!(blocked.status(), 429);
    assert_eq!(blocked.headers()["retry-after"], "30");

    server.clock.advance(30);
    assert_eq!(wrong().await.status(), 403);
    assert_eq!(right().await.headers()["retry-after"], "60");

    server.clock.advance(60);
    assert_eq!(right().await.status(), 204);
    assert_eq!(wrong().await.status(), 403);
}

#[tokio::test]
async fn session_lasts_seven_days_from_the_last_use() {
    const DAY: i64 = 24 * 60 * 60;
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    server.clock.advance(5 * DAY);
    assert_eq!(
        session_status(&server, &admin.cookie).await["authenticated"],
        true
    );
    server.clock.advance(5 * DAY);
    assert_eq!(
        session_status(&server, &admin.cookie).await["authenticated"],
        true
    );
    server.clock.advance(7 * DAY);
    assert_eq!(
        session_status(&server, &admin.cookie).await["authenticated"],
        false
    );
}

#[tokio::test]
async fn expired_session_is_refused() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    server.clock.advance(7 * 24 * 60 * 60);
    assert_eq!(try_logout(&admin, |_| ()).await, 401);
}

#[tokio::test]
async fn reset_password_ends_sessions() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    rookery::auth::reset_password(&server.state.db)
        .await
        .unwrap();
    assert_eq!(try_logout(&admin, |_| ()).await, 401);
    let server = server.restart().await;
    assert!(server.state.auth.setup_code().is_some());
}
