mod support;

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use reqwest::Method;
use rookery::links::suggest_on;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{TestServer, node_input};

const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

#[tokio::test]
async fn suggest_knows_https() {
    let fake = FakePve::start().await;
    let secure = fake.endpoint().port;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let plain = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, axum::Router::new()).await });
    let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = unused.local_addr().unwrap().port();
    drop(unused);
    let found = suggest_on(HERE, &[plain, closed, secure]).await;
    let found: Vec<_> = found.into_iter().map(|link| link.address).collect();
    assert_eq!(
        found,
        [format!(":{plain}"), format!("https://127.0.0.1:{secure}")]
    );
}

#[tokio::test]
async fn links_are_kept_and_checked() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let (_, body) = admin
        .send(Method::POST, "/api/nodes", node_input(&fake))
        .await;
    let id = body["node"]["id"].as_i64().unwrap();
    while server.state.guests.get(id, 102).is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let url = format!("/api/nodes/{id}/guests/102/links");
    let links = json!([{ "name": "Home", "address": ":8123" }]);
    let (status, guest) = admin.send(Method::PUT, &url, links.clone()).await;
    assert_eq!((status, &guest["links"]), (200, &links));
    let bad = json!([{ "name": "Home", "address": "javascript:alert(1)" }]);
    let (status, body) = admin.send(Method::PUT, &url, bad).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (422, &json!("invalid_link"))
    );
    assert_eq!(server.get(&url).await.status(), 405);
    let cookie = admin.cookie.clone();
    let server = server.restart().await;
    let admin = server.with_cookie(cookie).await;
    let (_, guest) = admin.get(&format!("/api/nodes/{id}/guests/102")).await;
    assert_eq!(guest["links"], links);
    // A stopped VM has no address to look at.
    let path = format!("/api/nodes/{id}/guests/103/links/suggest");
    let (status, body) = admin.send(Method::POST, &path, Value::Null).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("no_address"))
    );
}
