#![allow(dead_code)]

pub mod agent;
#[allow(dead_code)]
pub mod client;
pub mod fake_console;
pub mod fake_pve;
#[allow(dead_code)]
pub mod pdm;

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response};
use rookery::clock::Clock;
use rookery::{
    AppState,
    config::{ApiListen, Config, Timing},
};
use serde_json::{Value, json};
use tempfile::TempDir;

thread_local! {
    /// Each test runs in its own thread, so it can listen on its own port.
    pub static WAKE_PORT: std::cell::Cell<u16> = const { std::cell::Cell::new(9) };
}

thread_local! {
    /// How often the servers of this test read their nodes.
    pub static POLL: std::cell::Cell<Duration> =
        const { std::cell::Cell::new(Duration::from_millis(20)) };
}

pub fn config(data_dir: &Path) -> Config {
    Config {
        listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        api_listen: ApiListen::Off,
        data_dir: data_dir.to_owned(),
        tls_cert: None,
        tls_key: None,
        wake_port: WAKE_PORT.with(|port| port.get()),
        timing: Timing {
            poll: POLL.with(|poll| poll.get()),
            slow: Duration::from_millis(50),
            updates: Duration::from_secs(3600),
            addresses: Duration::from_secs(3600),
            save: Duration::from_millis(200),
            follow: Duration::from_millis(10),
            keep_alive: Duration::from_millis(100),
            wrong_token: Duration::from_millis(200),
            shell: Duration::from_secs(4),
        },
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
    /// Where only the API answers.
    pub api: SocketAddr,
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
        let api_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let api = api_listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            rookery::serve(served, listener, Some(api_listener))
                .await
                .unwrap();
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
            api,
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
        self.with_cookie(cookie(&response)).await
    }

    pub async fn with_cookie(&self, cookie: String) -> Admin<'_> {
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
    pub server: &'a TestServer,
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

    pub async fn node(&self, id: i64) -> Value {
        let (_, list) = self.get("/api/nodes").await;
        let mut entries = list.as_array().unwrap().iter();
        entries
            .find(|entry| entry["node"]["id"] == id)
            .unwrap()
            .clone()
    }

    pub async fn wait_for(&self, id: i64, wanted: impl Fn(&Value) -> bool) -> Value {
        let mut last = Value::Null;
        for _ in 0..500 {
            last = self.node(id).await;
            if wanted(&last) {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("still {last}");
    }

    pub async fn events(&self) -> Events {
        let request = self.request(Method::GET, "/api/events");
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        Events {
            response,
            text: String::new(),
        }
    }
}

/// Takes a database back to what an older version of Rookery wrote.
pub fn downgrade(connection: &rusqlite::Connection, version: u32) {
    let undo = [
        "DROP TABLE readings;",
        "DROP TABLE updates;",
        "DROP TABLE guests; DROP TABLE jobs;",
        "DROP INDEX one_api_prefix; ALTER TABLE nodes DROP COLUMN api_prefix;
         ALTER TABLE nodes DROP COLUMN api_name;
         DELETE FROM settings WHERE key = 'last_api_prefix';",
        "DROP TABLE api_grants; DROP TABLE api_tokens; DROP TABLE api_actions;
         ALTER TABLE guests DROP COLUMN identity;",
        "DROP TABLE api_tasks;",
        "DROP TABLE upgrades;",
        "DROP TABLE agents; ALTER TABLE jobs DROP COLUMN output;",
        "ALTER TABLE nodes DROP COLUMN grouped;",
        "DROP TABLE views;",
    ];
    for sql in undo[version as usize - 1..].iter().rev() {
        connection.execute_batch(sql).unwrap();
    }
    connection
        .pragma_update(None, "user_version", version)
        .unwrap();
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

pub struct Events {
    response: Response,
    text: String,
}

impl Events {
    /// The next list of nodes, or nothing when the server ends the stream.
    pub async fn next(&mut self) -> Option<Value> {
        self.next_of("nodes").await
    }

    pub async fn next_of(&mut self, wanted: &str) -> Option<Value> {
        loop {
            let (name, data) = self.read().await?;
            if name == wanted {
                return Some(data);
            }
        }
    }

    pub async fn next_name(&mut self) -> Option<String> {
        Some(self.read().await?.0)
    }

    /// Like a browser, it skips the events without a name or without data.
    async fn read(&mut self) -> Option<(String, Value)> {
        loop {
            if let Some((event, rest)) = self.text.split_once("\n\n") {
                let field = |name| event.lines().find_map(|line| line.strip_prefix(name));
                let found = field("event: ").zip(field("data: "));
                let found = found
                    .map(|(name, data)| (name.to_owned(), serde_json::from_str(data).unwrap()));
                self.text = rest.to_owned();
                if found.is_some() {
                    return found;
                }
            } else {
                let part = self.response.chunk().await.unwrap()?;
                self.text.push_str(str::from_utf8(&part).unwrap());
            }
        }
    }
}
