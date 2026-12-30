//! The API in the format of PDM: who may enter, and what every answer looks like.

mod support;

use std::time::{Duration, Instant};

use serde_json::json;
use support::TestServer;
use support::client::{Client, add, http1, reply};
use support::fake_pve::FakePve;

async fn status(server: &TestServer, header: &str) -> u16 {
    let request = http1().get(server.url("/api2/json/version"));
    let request = request.header("authorization", header);
    request.send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn one_token_opens_both() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let client = Client::full(&server, &admin).await;
    let pdm = client.pdm().get("/version").await;
    let version = json!({ "version": "1.2", "release": "2", "repoid": "rookery" });
    assert_eq!(*pdm.data(), version);
    assert!(!pdm.headers.contains_key("server"));
    assert_eq!(client.get("/version").await.data()["version"], "9.1.2");
    assert_eq!(*client.pdm().get("/ping").await.data(), "pong");
}

#[tokio::test]
async fn header_forms() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let pve = Client::full(&server, &admin).await.header;
    let secret = pve.rsplit_once('=').unwrap().1;
    let escaped = secret.replace('-', "%2D");
    for good in [
        format!("PDMAPIToken=rookery@pdm!full:{secret}"),
        format!("PDMAPIToken rookery@pdm!full:{secret}"),
        format!("PDMAPIToken=rookery@pdm!full:{escaped}"),
    ] {
        assert_eq!(status(&server, &good).await, 200, "{good}");
    }
    for wrong in [
        format!("PDMAPIToken=rookery@pve!full:{secret}"),
        format!("PDMAPIToken=rookery@pdm!full={secret}"),
        format!("PDMAPIToken=rookery@pdm!other:{secret}"),
        format!("PVEAPIToken=rookery@pdm!full={secret}"),
        format!("PDMAPIToken={pve}"),
        format!("{pve} PDMAPIToken=rookery@pdm!full:{secret}"),
        "PDMAPIToken=rookery@pdm!full:".to_owned(),
    ] {
        assert_eq!(status(&server, &wrong).await, 401, "{wrong}");
    }
}

#[tokio::test]
async fn port_8006_is_only_proxmox_ve() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let client = Client::full(&server, &admin).await;
    let url = format!("https://{}/api2/json/ping", server.api);
    let request = http1()
        .get(url)
        .header("authorization", client.pdm().header);
    assert_eq!(request.send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn wrong_token_waits() {
    let server = TestServer::start().await;
    let start = Instant::now();
    let request = http1().get(server.url("/api2/json/ping"));
    let request = request.header("authorization", "PDMAPIToken=rookery@pdm!full:x");
    let reply = reply(request.send().await.unwrap()).await;
    assert_eq!(reply.plain(), (401, "authentication failed"));
    assert!(start.elapsed() >= Duration::from_millis(200));
}

#[tokio::test]
async fn unknown_address() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    let pdm = Client::full(&server, &admin).await.pdm();
    let reply = pdm.get("/x").await;
    assert_eq!(reply.plain(), (404, "Path '/api2/json/x' not found."));
    // This one is of Proxmox VE.
    assert_eq!(pdm.get("/cluster/resources").await.status, 404);
    assert_eq!(pdm.post("/ping", &[]).await.status, 404);
    // PDM has it, and Rookery does not.
    let (status, text) = (501, "Rookery does not serve this call of PDM");
    assert_eq!(pdm.get("/access/users").await.plain(), (status, text));
}

#[tokio::test]
async fn errors_are_plain_text() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    add(&server, &admin, &fake, json!({})).await;
    let grants = json!([{ "privileges": ["VM.Audit"] }]);
    let client = Client::with(&server, &admin, "guests", grants).await;
    let reply = client.pdm().get("/remotes/remote/node-a/version").await;
    assert_eq!(reply.plain(), (403, "permission check failed"));
    let reply = client.pdm().get("/ping?x=1").await;
    let text = "parameter verification failed - 'x': schema does not allow additional properties";
    assert_eq!(reply.plain(), (400, text));
}
