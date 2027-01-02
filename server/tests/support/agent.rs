//! An agent in guest 102 of the false node.

use reqwest::{Method, Response};
use serde_json::Value;

use super::fake_pve::FakePve;
use super::{Admin, TestServer, node_input};

pub const CARD: &str = "02:00:00:00:01:02";

pub async fn add(admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    for _ in 0..500 {
        if admin.server.state.guests.identity(id, 102).is_some() {
            return id;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no guests");
}

pub fn path(id: i64) -> String {
    format!("/api/nodes/{id}/guests/102/agent")
}

pub async fn invitation(admin: &Admin<'_>, id: i64) -> Value {
    let (status, body) = admin.send(Method::POST, &path(id), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    body
}

pub async fn invite(admin: &Admin<'_>, id: i64) -> String {
    let body = invitation(admin, id).await;
    body["code"].as_str().unwrap().to_owned()
}

pub async fn join(server: &TestServer, code: &str, cards: &str) -> Response {
    let request = server.http.post(server.url("/agent/v1/join"));
    let request = request.header("x-rookery-cards", cards);
    let request = request.body(format!("code\t{code}\n"));
    request.send().await.unwrap()
}

pub async fn joined(server: &TestServer, code: &str) -> String {
    let response = join(server, code, CARD).await;
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    text.trim().strip_prefix("key\t").unwrap().to_owned()
}

pub async fn ask(server: &TestServer, key: &str, cards: &str) -> Response {
    call(server, key, cards, "ask", "").await
}

pub async fn code_of(response: Response) -> (u16, String) {
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap();
    (status, body["error"]["code"].as_str().unwrap().to_owned())
}

pub async fn call(server: &TestServer, key: &str, cards: &str, what: &str, body: &str) -> Response {
    let request = server.http.post(server.url(&format!("/agent/v1/{what}")));
    let request = request.bearer_auth(key).header("x-rookery-cards", cards);
    request.body(body.to_owned()).send().await.unwrap()
}

/// What the agent is told to do.
pub async fn told(server: &TestServer, key: &str) -> String {
    let answer = ask(server, key, CARD).await;
    assert_eq!(answer.status(), 200);
    answer.text().await.unwrap().trim_end().to_owned()
}

pub async fn report(server: &TestServer, key: &str, text: &str) {
    let answer = call(server, key, CARD, "report", text).await;
    assert_eq!(answer.status(), 204);
}

/// What an agent says at the end of an update.
pub async fn result(server: &TestServer, key: &str, number: i64, text: &str) -> u16 {
    let what = format!("result/{number}");
    call(server, key, CARD, &what, text).await.status().as_u16()
}
