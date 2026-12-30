//! A client of the API that looks like Proxmox.

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use super::fake_pve::FakePve;
use super::{Admin, PASSWORD, TestServer, node_input};

pub struct Client<'a> {
    server: &'a TestServer,
    http: reqwest::Client,
    pub id: i64,
    pub header: String,
}

/// Only HTTP/1.1 has a text in the status line.
pub fn http1() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .http1_only()
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap()
}

pub struct Reply {
    pub status: u16,
    /// The text in the status line.
    pub reason: String,
    pub headers: reqwest::header::HeaderMap,
    pub body: Value,
    /// The body as it came. The errors of PDM are only text.
    pub text: String,
}

impl Reply {
    pub fn data(&self) -> &Value {
        assert_eq!(self.status, 200, "{} {}", self.reason, self.body);
        &self.body["data"]
    }

    /// An error of PDM, whose body is only the text.
    pub fn plain(&self) -> (u16, &str) {
        assert_eq!(
            self.headers["content-type"],
            "application/json;charset=UTF-8"
        );
        (self.status, &self.text)
    }

    /// The status, with the text of the status line.
    pub fn error(&self) -> (u16, &str) {
        if self.status != 401 {
            let message = self.body["message"].as_str().unwrap_or_default();
            assert_eq!(message.trim_end(), self.reason);
            assert_eq!(self.body["data"], Value::Null);
        }
        (self.status, &self.reason)
    }
}

/// Adds a node and waits for its guests.
pub async fn add(server: &TestServer, admin: &Admin<'_>, fake: &FakePve, more: Value) -> i64 {
    let mut input = node_input(fake);
    input["name"] = json!(format!("Node {}", fake.endpoint().port));
    for (key, value) in more.as_object().unwrap() {
        input[key] = value.clone();
    }
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    until(|| server.state.guests.identity(id, 102).is_some()).await;
    admin
        .wait_for(id, |node| node["view"]["state"] == "online")
        .await;
    id
}

pub async fn until(done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it did not happen");
}

impl<'a> Client<'a> {
    pub async fn with(
        server: &'a TestServer,
        admin: &Admin<'_>,
        name: &str,
        grants: Value,
    ) -> Client<'a> {
        let input = json!({
            "name": name, "expires_at": null, "grants": grants, "password": PASSWORD,
        });
        let (status, body) = admin.send(Method::POST, "/api/tokens", input).await;
        assert_eq!(status, 201, "{body}");
        let secret = body["secret"].as_str().unwrap();
        Client {
            server,
            http: http1(),
            id: body["token"]["id"].as_i64().unwrap(),
            header: format!("PVEAPIToken=rookery@pve!{name}={secret}"),
        }
    }

    /// A client with every privilege that can be given.
    pub async fn full(server: &'a TestServer, admin: &Admin<'_>) -> Client<'a> {
        let open = rookery::gateway::Privilege::ALL.into_iter();
        let open: Vec<_> = open.filter(|one| one.is_open()).collect();
        Self::with(server, admin, "full", json!([{ "privileges": open }])).await
    }

    /// The same token in the format of PDM.
    pub fn pdm(&self) -> Client<'a> {
        let (name, secret) = self.header.rsplit_once('=').unwrap();
        let name = name.replace("PVEAPIToken=rookery@pve", "PDMAPIToken=rookery@pdm");
        Client {
            server: self.server,
            http: http1(),
            id: self.id,
            header: format!("{name}:{secret}"),
        }
    }

    pub async fn json(&self, method: Method, path: &str, body: Value) -> Reply {
        let url = self.server.url(&format!("/api2/json{path}"));
        let request = self.http.request(method, url).json(&body);
        let request = request.header("authorization", &self.header);
        reply(request.send().await.unwrap()).await
    }

    pub async fn get(&self, path: &str) -> Reply {
        self.send(Method::GET, path, &[]).await
    }

    pub async fn post(&self, path: &str, form: &[(&str, &str)]) -> Reply {
        self.send(Method::POST, path, form).await
    }

    pub async fn send(&self, method: Method, path: &str, form: &[(&str, &str)]) -> Reply {
        let url = self.server.url(&format!("/api2/json{path}"));
        let mut request = self.http.request(method, url);
        request = request.header("authorization", &self.header);
        if !form.is_empty() {
            request = request.form(form);
        }
        reply(request.send().await.unwrap()).await
    }
}

pub async fn reply(response: reqwest::Response) -> Reply {
    let reason = response.extensions().get::<hyper::ext::ReasonPhrase>();
    let reason = reason.map(|reason| String::from_utf8_lossy(reason.as_bytes()).into_owned());
    let status = response.status();
    let headers = response.headers().clone();
    let text = response.text().await.unwrap();
    Reply {
        status: status.as_u16(),
        reason: reason
            .or_else(|| status.canonical_reason().map(str::to_owned))
            .unwrap_or_default(),
        headers,
        body: serde_json::from_str(&text).unwrap_or(Value::Null),
        text,
    }
}
