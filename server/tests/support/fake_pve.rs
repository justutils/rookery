//! A small server that answers like the API of a Proxmox VE node.

use super::fake_console::{self, Behind, Consoles};
use std::collections::HashMap;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Bytes, to_bytes};
use axum::extract::{FromRequestParts, Request, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum_server::Handle;
use axum_server::tls_rustls::RustlsConfig;
use flate2::Compression;
use flate2::write::GzEncoder;
use hyper::ext::ReasonPhrase;
use rookery::pve::{Endpoint, Token};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const SECRET: &str = "11111111-2222-3333-4444-555555555555";

#[derive(Clone, Debug)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub query: String,
    pub authorization: String,
    pub cookie: String,
    pub csrf: String,
    pub body: String,
}

struct Answer {
    status: u16,
    /// The data. When `status` is an error, the reason, or an object with `message` and `errors`.
    data: Value,
    delay: Duration,
}

/// The login of root@pam.
#[derive(Clone)]
pub struct Root {
    pub password: String,
    /// What Proxmox writes in the challenge, such as `{"totp":true}`, and the right answer.
    pub second: Option<(String, String)>,
}

pub const TICKET: &str = "PVE:root@pam:6B49D200::cm9vdC10aWNrZXQ+/w==";
pub const CSRF: &str = "6B49D200:Y3NyZi10b2tlbg";

#[derive(Default)]
struct Shared {
    root: Option<Root>,
    answers: HashMap<(String, String), Answer>,
    requests: Vec<Recorded>,
    consoles: Consoles,
}

pub struct FakePve {
    address: SocketAddr,
    certificate: (Vec<u8>, Vec<u8>),
    shared: Arc<Mutex<Shared>>,
    handle: Handle<SocketAddr>,
    tls: Option<RustlsConfig>,
}

impl FakePve {
    /// A standalone node called node-a, with version 9.1 and every permission.
    pub async fn start() -> FakePve {
        Self::start_on(0).await
    }

    /// The same node with another name.
    pub async fn named(name: &str) -> FakePve {
        let fake = Self::start().await;
        {
            let mut shared = fake.shared.lock().unwrap();
            let answers = std::mem::take(&mut shared.answers);
            for ((method, path), mut answer) in answers {
                let text = answer.data.to_string().replace("node-a", name);
                answer.data = serde_json::from_str(&text).unwrap();
                let key = (method, path.replace("node-a", name));
                shared.answers.insert(key, answer);
            }
        }
        fake
    }

    pub async fn start_on(port: u16) -> FakePve {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        let mut fake = FakePve {
            address: listener.local_addr().unwrap(),
            certificate: new_certificate(),
            shared: Arc::default(),
            handle: Handle::new(),
            tls: None,
        };
        for (path, text) in [
            ("/version", include_str!("../fixtures/pve/version.json")),
            (
                "/cluster/status",
                include_str!("../fixtures/pve/cluster-status.json"),
            ),
            (
                "/access/permissions",
                include_str!("../fixtures/pve/permissions.json"),
            ),
            (
                "/cluster/resources",
                include_str!("../fixtures/pve/cluster-resources.json"),
            ),
            ("/nodes", include_str!("../fixtures/pve/nodes.json")),
            (
                "/nodes/node-a/status",
                include_str!("../fixtures/pve/node-status.json"),
            ),
            (
                "/nodes/node-a/qemu",
                include_str!("../fixtures/pve/qemu.json"),
            ),
            (
                "/nodes/node-a/lxc",
                include_str!("../fixtures/pve/lxc.json"),
            ),
            (
                "/nodes/node-a/storage",
                include_str!("../fixtures/pve/storage.json"),
            ),
            (
                "/nodes/node-a/storage/local/content?content=vztmpl",
                include_str!("../fixtures/pve/storage-content-vztmpl.json"),
            ),
            (
                "/nodes/node-a/storage/local/content?content=iso",
                include_str!("../fixtures/pve/storage-content-iso.json"),
            ),
            (
                "/nodes/node-a/network",
                include_str!("../fixtures/pve/network-bridges.json"),
            ),
            (
                "/nodes/node-a/aplinfo",
                include_str!("../fixtures/pve/aplinfo.json"),
            ),
            (
                "/nodes/node-a/rrddata",
                include_str!("../fixtures/pve/rrddata-hour.json"),
            ),
            (
                "/nodes/node-a/tasks",
                include_str!("../fixtures/pve/tasks.json"),
            ),
            (
                "/nodes/node-a/journal",
                include_str!("../fixtures/pve/journal.json"),
            ),
            (
                "/nodes/node-a/apt/update",
                include_str!("../fixtures/pve/apt-update.json"),
            ),
            (
                "/nodes/node-a/apt/versions",
                include_str!("../fixtures/pve/apt-versions.json"),
            ),
            (
                "/nodes/node-a/lxc/102/config",
                include_str!("../fixtures/pve/lxc-config.json"),
            ),
            (
                "/nodes/node-a/lxc/102/pending",
                include_str!("../fixtures/pve/lxc-pending.json"),
            ),
            (
                "/nodes/node-a/lxc/102/interfaces",
                include_str!("../fixtures/pve/lxc-interfaces.json"),
            ),
            (
                "/nodes/node-a/lxc/102/snapshot",
                include_str!("../fixtures/pve/lxc-snapshots.json"),
            ),
            (
                "/nodes/node-a/qemu/101/config",
                include_str!("../fixtures/pve/qemu-config.json"),
            ),
            (
                "/nodes/node-a/qemu/101/pending",
                include_str!("../fixtures/pve/qemu-pending.json"),
            ),
            (
                "/nodes/node-a/qemu/101/agent/network-get-interfaces",
                include_str!("../fixtures/pve/agent-interfaces.json"),
            ),
            (
                "/nodes/node-a/qemu/101/snapshot",
                include_str!("../fixtures/pve/qemu-snapshots.json"),
            ),
        ] {
            fake.respond("GET", path, 200, serde_json::from_str(text).unwrap());
        }
        for guest in ["lxc/102", "qemu/101"] {
            let path = format!("/nodes/node-a/{guest}/feature");
            fake.respond("GET", &path, 200, json!({ "hasFeature": 1 }));
        }
        fake.respond("POST", "/nodes/node-a/status", 200, Value::Null);
        fake.respond("GET", "/cluster/nextid", 200, json!("103"));
        for (path, data) in fake_console::answers() {
            fake.respond("POST", path, 200, data);
        }
        fake.listen(listener).await;
        fake
    }

    async fn listen(&mut self, listener: TcpListener) {
        listener.set_nonblocking(true).unwrap();
        let (cert, key) = self.certificate.clone();
        let tls = RustlsConfig::from_der(vec![cert], key).await.unwrap();
        self.tls = Some(tls.clone());
        let app = Router::new()
            .fallback(answer)
            .with_state(self.shared.clone());
        self.handle = Handle::new();
        let server = axum_server::from_tcp_rustls(listener, tls)
            .unwrap()
            .handle(self.handle.clone());
        tokio::spawn(async move { server.serve(app.into_make_service()).await });
    }

    pub fn endpoint(&self) -> Endpoint {
        Endpoint {
            host: self.address.ip().to_string(),
            port: self.address.port(),
        }
    }

    pub fn fingerprint(&self) -> String {
        let digest = hex::encode_upper(Sha256::digest(&self.certificate.0));
        let pairs: Vec<_> = digest
            .as_bytes()
            .chunks(2)
            .map(|pair| str::from_utf8(pair).unwrap())
            .collect();
        pairs.join(":")
    }

    pub fn token() -> Token {
        Token {
            id: "user@pve!panel".to_owned(),
            secret: SECRET.to_owned(),
        }
    }

    pub fn set_root(&self, password: &str, second: Option<(&str, &str)>) {
        self.shared.lock().unwrap().root = Some(Root {
            password: password.to_owned(),
            second: second.map(|(kinds, code)| (kinds.to_owned(), code.to_owned())),
        });
    }

    pub fn respond(&self, method: &str, path: &str, status: u16, data: Value) {
        self.respond_after(Duration::ZERO, method, path, status, data);
    }

    pub fn respond_after(
        &self,
        delay: Duration,
        method: &str,
        path: &str,
        status: u16,
        data: Value,
    ) {
        let key = (method.to_owned(), path.to_owned());
        let answer = Answer {
            status,
            data,
            delay,
        };
        self.shared.lock().unwrap().answers.insert(key, answer);
    }

    /// Makes every known GET fail with `status`.
    pub fn fail_all(&self, status: u16, reason: &str) {
        for ((method, _), answer) in &mut self.shared.lock().unwrap().answers {
            if method == "GET" {
                answer.status = status;
                answer.data = json!(reason);
            }
        }
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.shared.lock().unwrap().requests.clone()
    }

    pub fn forget_requests(&self) {
        self.shared.lock().unwrap().requests.clear();
    }

    /// Closes the port, as when the node is powered off.
    pub fn stop(&self) {
        self.handle.shutdown();
    }

    /// Opens the same port again, with the same certificate and answers.
    pub async fn resume(&mut self) {
        for _ in 0..100 {
            if let Ok(listener) = TcpListener::bind(self.address) {
                return self.listen(listener).await;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the port is still in use");
    }

    pub fn change_certificate(&mut self) {
        self.certificate = new_certificate();
    }

    /// The next connection sees another certificate. The open ones stay.
    pub async fn swap_certificate(&self) {
        let (cert, key) = new_certificate();
        let tls = self.tls.as_ref().unwrap();
        tls.reload_from_der(vec![cert], key).await.unwrap();
    }

    pub fn consoles(&self) -> Consoles {
        self.shared.lock().unwrap().consoles.clone()
    }
}

fn new_certificate() -> (Vec<u8>, Vec<u8>) {
    let new = rcgen::generate_simple_self_signed(vec!["node-a".to_owned()]).unwrap();
    (new.cert.der().to_vec(), new.signing_key.serialize_der())
}

async fn answer(State(shared): State<Arc<Mutex<Shared>>>, request: Request) -> Response {
    let (mut parts, body) = request.into_parts();
    let socket = WebSocketUpgrade::from_request_parts(&mut parts, &()).await;
    let body: Bytes = to_bytes(body, usize::MAX).await.unwrap();
    let method = parts.method.to_string();
    let path = parts.uri.path().strip_prefix("/api2/json").unwrap_or("?");
    let header = |name: &str| {
        let value = parts.headers.get(name);
        value.map_or(String::new(), |value| value.to_str().unwrap().to_owned())
    };
    let found = {
        let mut shared = shared.lock().unwrap();
        shared.requests.push(Recorded {
            method: method.clone(),
            path: path.to_owned(),
            query: parts.uri.query().unwrap_or_default().to_owned(),
            authorization: header("authorization"),
            cookie: header("cookie"),
            csrf: header("csrfpreventiontoken"),
            body: String::from_utf8(body.to_vec()).unwrap(),
        });
        // An answer for this very query comes first.
        let query = parts.uri.query().unwrap_or_default();
        let exact = (method.clone(), format!("{path}?{query}"));
        // Then one only for who has a ticket.
        let root = (format!("root {method}"), path.to_owned());
        let root = shared.answers.get(&root);
        let root = root.filter(|_| parts.headers.contains_key("cookie"));
        shared
            .answers
            .get(&exact)
            .or(root)
            .or_else(|| shared.answers.get(&(method, path.to_owned())))
            .map(|answer| (answer.status, answer.data.clone(), answer.delay))
    };
    if path.ends_with("/vncwebsocket") {
        let shared = shared.lock().unwrap();
        // The proxy that the client asked for last says what is behind the port.
        let mut asked = shared.requests.iter().rev();
        let proxy = asked.find(|request| request.path.ends_with("proxy"));
        let behind = proxy.map_or(Behind::Guest, |request| {
            match (request.path.as_str(), request.body.as_str()) {
                ("/nodes/node-a/termproxy", "cmd=login") => Behind::Login,
                ("/nodes/node-a/termproxy", _) => Behind::Upgrade,
                (path, _) if path.ends_with("/vncproxy") => Behind::Screen,
                _ => Behind::Guest,
            }
        });
        let consoles = shared.consoles.clone();
        let query = parts.uri.query().unwrap_or_default();
        return consoles.open(behind, query, socket.unwrap());
    }
    let root = shared.lock().unwrap().root.clone();
    let found = match root {
        Some(root) if path == "/access/ticket" => {
            let (status, data) = log_in(&root, &body);
            Some((status, data, Duration::ZERO))
        }
        _ => found,
    };
    let Some((status, data, delay)) = found else {
        return StatusCode::NOT_IMPLEMENTED.into_response();
    };
    tokio::time::sleep(delay).await;
    let status_code = StatusCode::from_u16(status).unwrap();
    if status == 200 && path.ends_with("/journal") {
        // Proxmox compresses this one whatever the client accepts.
        let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
        write!(gzip, "{}", json!({ "data": data })).unwrap();
        let headers = [
            ("content-encoding", "gzip"),
            ("content-type", "application/json"),
        ];
        return (headers, gzip.finish().unwrap()).into_response();
    }
    if status == 200 {
        return axum::Json(json!({ "data": data })).into_response();
    }
    // Proxmox puts the reason in the status line, and in the body too.
    let message = data.get("message").unwrap_or(&data);
    let reason = message.as_str().unwrap_or("error").to_owned();
    let mut body = json!({ "data": null, "message": format!("{reason}\n") });
    if let Some(errors) = data.get("errors") {
        body["errors"] = errors.clone();
    }
    let mut response = (status_code, axum::Json(body)).into_response();
    response
        .extensions_mut()
        .insert(ReasonPhrase::try_from(reason).unwrap());
    response
}

fn log_in(root: &Root, body: &[u8]) -> (u16, Value) {
    let body = std::str::from_utf8(body).unwrap();
    let form = reqwest::Url::parse(&format!("form:?{body}")).unwrap();
    let form: HashMap<String, String> = form.query_pairs().into_owned().collect();
    let get = |name: &str| form.get(name).map_or("", String::as_str);
    let ticket = |ticket: &str| {
        let user = get("username");
        json!({ "username": user, "ticket": ticket, "CSRFPreventionToken": CSRF })
    };
    let refused = (401, json!("authentication failure"));
    if get("username") != "root@pam" {
        return refused;
    }
    let challenge = |kinds: &str| {
        let kinds = kinds.replace(':', "%3A");
        format!("PVE:!tfa!{kinds}:6B49D200::aGFsZi10aWNrZXQ=")
    };
    match &root.second {
        Some((kinds, code)) if form.contains_key("tfa-challenge") => {
            let known = get("tfa-challenge") == challenge(kinds);
            let right = known && get("password") == format!("totp:{code}");
            if right {
                (200, ticket(TICKET))
            } else {
                refused
            }
        }
        _ if get("password") != root.password => refused,
        Some((kinds, _)) => {
            let mut answer = ticket(&challenge(kinds));
            answer["NeedTFA"] = json!(1);
            (200, answer)
        }
        None => (200, ticket(TICKET)),
    }
}
