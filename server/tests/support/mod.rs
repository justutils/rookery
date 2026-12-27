#![allow(dead_code)]

pub mod fake_pve;

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use reqwest::{Method, RequestBuilder, Response};
use rookery::clock::Clock;
use rookery::{AppState, config::Config};
use serde_json::{Value, json};
use tempfile::TempDir;

pub fn config(data_dir: &Path) -> Config {
    Config {
        listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        data_dir: data_dir.to_owned(),
        tls_cert: None,
        tls_key: None,
    }
}

pub const PASSWORD: &str = "correct horse battery";

pub struct TestClock(AtomicI64);

impl TestClock {
    pub fn advance(&self, seconds: i64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

pub struct TestServer {
    pub state: AppState,
    pub clock: Arc<TestClock>,
    pub dir: TempDir,
    pub address: SocketAddr,
    pub http: reqwest::Client,
    task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    pub async fn start() -> TestServer {
        Self::start_in(tempfile::tempdir().unwrap()).await
    }

    async fn start_in(dir: TempDir) -> TestServer {
        let clock = Arc::new(TestClock(AtomicI64::new(1_800_000_000)));
        let state = AppState::open_with(config(dir.path()), clock.clone())
            .await
            .unwrap();
        let served = state.clone();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            rookery::serve(served, listener).await.unwrap();
        });
        let http = reqwest::Client::builder()
            .no_proxy()
            .tls_danger_accept_invalid_certs(true)
            .tls_info(true)
            .build()
            .unwrap();
        TestServer {
            state,
            clock,
            dir,
            address,
            http,
            task,
        }
    }

    pub async fn restart(self) -> TestServer {
        self.task.abort();
        let _ = self.task.await;
        Self::start_in(self.dir).await
    }

    pub fn url(&self, path: &str) -> String {
        format!("https://{}{path}", self.address)
    }

    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.http.get(self.url(path)).send().await.unwrap()
    }

    pub async fn certificate(&self) -> Vec<u8> {
        let response = self.get("/api/health").await;
        let info = response
            .extensions()
            .get::<reqwest::tls::TlsInfo>()
            .unwrap();
        info.peer_certificate().unwrap().to_vec()
    }

    pub fn origin(&self) -> String {
        self.url("")
    }

    pub async fn post(&self, path: &str, body: Value) -> Response {
        self.http
            .post(self.url(path))
            .header("origin", self.origin())
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    pub async fn set_up(&self) -> Admin<'_> {
        let code = self.state.auth.setup_code().unwrap();
        let response = self
            .post("/api/setup", json!({ "code": code, "password": PASSWORD }))
            .await;
        assert_eq!(response.status(), 204);
        self.admin(&response).await
    }

    async fn admin(&self, response: &Response) -> Admin<'_> {
        let cookie = cookie(response);
        let session: Value = self
            .http
            .get(self.url("/api/session"))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let csrf = session["csrf"].as_str().unwrap().to_owned();
        Admin {
            server: self,
            cookie,
            csrf,
        }
    }
}

/// A logged in browser.
pub struct Admin<'a> {
    server: &'a TestServer,
    pub cookie: String,
    pub csrf: String,
}

impl Admin<'_> {
    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.server
            .http
            .request(method, self.server.url(path))
            .header("cookie", &self.cookie)
            .header("origin", self.server.origin())
            .header("x-csrf-token", &self.csrf)
    }

    pub async fn send(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let response = self.request(method, path).json(&body).send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        self.send(Method::GET, path, Value::Null).await
    }
}

pub fn cookie(response: &Response) -> String {
    let header = response.headers()["set-cookie"].to_str().unwrap();
    header.split(';').next().unwrap().to_owned()
}

/// What the form sends to add `fake`.
pub fn node_input(fake: &fake_pve::FakePve) -> Value {
    let endpoint = fake.endpoint();
    json!({
        "name": "Node A",
        "host": format!("{}:{}", endpoint.host, endpoint.port),
        "fingerprint": fake.fingerprint(),
        "token_id": "user@pve!panel",
        "token_secret": fake_pve::SECRET,
        "mode": "on_demand",
        "mac": "02-00-00-00-00-01",
        "broadcast": null,
        "hosts_panel": false,
    })
}

/// The configuration of a node in a list.
pub fn node_of(entry: &Value) -> &Value {
    entry.get("node").unwrap_or(entry)
}
