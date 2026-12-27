use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use hyper::ext::ReasonPhrase;
use reqwest::header::{AUTHORIZATION, HeaderValue};
use reqwest::{Client, RequestBuilder, Response, redirect};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::fingerprint::Pin;
use super::types::{
    self, ClusterEntry, GuestEntry, JournalRecord, StorageEntry, TaskEntry, VersionEntry,
};
use super::{
    Endpoint, Guest, GuestKind, GuestStatus, Level, LogEntry, NodeStatus, Package, Permissions,
    PveError, Range, Sample, Storage, Task, Token, Version,
};

const TIMEOUT: Duration = Duration::from_secs(5);
/// For answers that make the node read disks, databases or logs.
const SLOW_TIMEOUT: Duration = Duration::from_secs(30);

/// Talks to one node. The certificate is checked before the token is sent.
#[derive(Clone)]
pub struct PveClient {
    http: Client,
    pin: Arc<Pin>,
    base: String,
    authorization: HeaderValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeCommand {
    Shutdown,
    Reboot,
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

impl PveClient {
    pub fn new(endpoint: Endpoint, fingerprint: &str, token: Token) -> Result<PveClient, PveError> {
        let pin = Pin::new(Some(fingerprint));
        let value = format!("PVEAPIToken={}={}", token.id, token.secret);
        let mut authorization = HeaderValue::from_str(&value)
            .map_err(|_| PveError::Invalid("the token has characters it cannot have".into()))?;
        authorization.set_sensitive(true);
        Ok(PveClient {
            http: http_client(&pin)?,
            pin,
            base: format!("{}/api2/json", endpoint.url()),
            authorization,
        })
    }

    pub async fn version(&self) -> Result<Version, PveError> {
        self.get("/version").await
    }

    /// The name of the cluster the node belongs to, if any.
    pub async fn cluster_name(&self) -> Result<Option<String>, PveError> {
        let entries: Vec<ClusterEntry> = self.get("/cluster/status").await?;
        let cluster = entries.into_iter().find(|entry| entry.kind == "cluster");
        Ok(cluster.map(|entry| entry.name))
    }

    pub async fn node_name(&self) -> Result<String, PveError> {
        let entries: Vec<ClusterEntry> = self.get("/cluster/status").await?;
        entries
            .into_iter()
            .find(|entry| entry.kind == "node" && entry.local)
            .map(|entry| entry.name)
            // The name becomes part of the address of later calls.
            .filter(|name| crate::nodes::is_host_name(name))
            .ok_or_else(|| PveError::Invalid("the node does not say its name".to_owned()))
    }

    pub async fn permissions(&self) -> Result<Permissions, PveError> {
        self.get("/access/permissions").await
    }

    pub async fn node_status(&self, node: &str) -> Result<NodeStatus, PveError> {
        self.get(&format!("/nodes/{node}/status")).await
    }

    /// The running VMs and containers, sorted by ID.
    pub async fn running_guests(&self, node: &str) -> Result<Vec<Guest>, PveError> {
        let guests = self.guests(node).await?.into_iter();
        let running = guests.filter(|guest| guest.running);
        Ok(running
            .map(|guest| Guest {
                vmid: guest.vmid,
                name: guest.name,
                kind: guest.kind,
            })
            .collect())
    }

    /// The VMs and containers without the templates, sorted by ID.
    pub async fn guests(&self, node: &str) -> Result<Vec<GuestStatus>, PveError> {
        let mut guests = Vec::new();
        for (path, kind) in [("qemu", GuestKind::Vm), ("lxc", GuestKind::Container)] {
            let entries: Vec<GuestEntry> = self.get_slow(&format!("/nodes/{node}/{path}")).await?;
            let entries = entries.into_iter().filter(|entry| !entry.template);
            guests.extend(entries.map(|entry| entry.into_status(kind)));
        }
        guests.sort_by_key(|guest| guest.vmid);
        Ok(guests)
    }

    /// Only the storages that can be used now.
    pub async fn storages(&self, node: &str) -> Result<Vec<Storage>, PveError> {
        let path = format!("/nodes/{node}/storage?enabled=1");
        let entries: Vec<StorageEntry> = self.get_slow(&path).await?;
        let mut storages: Vec<_> = entries
            .into_iter()
            .filter(|entry| entry.active)
            .map(|entry| entry.storage)
            .collect();
        storages.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(storages)
    }

    pub async fn history(&self, node: &str, range: Range) -> Result<Vec<Sample>, PveError> {
        let range = range.as_str();
        self.get_slow(&format!(
            "/nodes/{node}/rrddata?timeframe={range}&cf=AVERAGE"
        ))
        .await
    }

    /// Running and finished tasks.
    pub async fn tasks(&self, node: &str, limit: u32) -> Result<Vec<Task>, PveError> {
        let path = format!("/nodes/{node}/tasks?source=all&limit={limit}");
        let entries: Vec<TaskEntry> = self.get(&path).await?;
        Ok(entries.into_iter().map(Task::from).collect())
    }

    /// When the node last downloaded the lists of packages, if it remembers it.
    pub async fn last_update_check(&self, node: &str) -> Result<Option<i64>, PveError> {
        let path = format!("/nodes/{node}/tasks?typefilter=aptupdate&statusfilter=ok&limit=1");
        let entries: Vec<TaskEntry> = self.get(&path).await?;
        Ok(entries.first().and_then(|entry| entry.endtime))
    }

    /// The latest messages. Nodes older than 9.2.4 need `level` to be `None`.
    pub async fn journal(
        &self,
        node: &str,
        level: Option<Level>,
        limit: u32,
    ) -> Result<Vec<LogEntry>, PveError> {
        let path = format!("/nodes/{node}/journal?lastentries={limit}");
        if let Some(level) = level {
            let path = format!("{path}&structured=1&priority={}", level.priority());
            let records: Vec<JournalRecord> = self.get_slow(&path).await?;
            return Ok(records
                .into_iter()
                .filter_map(JournalRecord::into_entry)
                .collect());
        }
        let lines: Vec<String> = self.get_slow(&path).await?;
        // The first and the last are positions in the journal, not messages.
        let messages = lines.len().saturating_sub(2);
        let lines = lines.into_iter().skip(1).take(messages);
        Ok(lines
            .map(|message| LogEntry {
                time: None,
                source: String::new(),
                message,
                level: None,
            })
            .collect())
    }

    /// From the list that the node downloaded by itself.
    pub async fn pending_updates(&self, node: &str) -> Result<Vec<Package>, PveError> {
        self.get_slow(&format!("/nodes/{node}/apt/update")).await
    }

    /// The kernel that a reboot would start, if it is newer than the running one.
    pub async fn waiting_kernel(&self, node: &str) -> Result<Option<String>, PveError> {
        let path = format!("/nodes/{node}/apt/versions");
        let packages: Vec<VersionEntry> = self.get_slow(&path).await?;
        Ok(types::waiting_kernel(&packages))
    }

    pub async fn node_command(&self, node: &str, command: NodeCommand) -> Result<(), PveError> {
        let command = match command {
            NodeCommand::Shutdown => "shutdown",
            NodeCommand::Reboot => "reboot",
        };
        let url = format!("{}/nodes/{node}/status", self.base);
        let request = self.http.post(url).form(&[("command", command)]);
        self.send(request).await?;
        Ok(())
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, PveError> {
        self.get_within(path, TIMEOUT).await
    }

    async fn get_slow<T: DeserializeOwned>(&self, path: &str) -> Result<T, PveError> {
        self.get_within(path, SLOW_TIMEOUT).await
    }

    async fn get_within<T: DeserializeOwned>(
        &self,
        path: &str,
        limit: Duration,
    ) -> Result<T, PveError> {
        let request = self.http.get(format!("{}{path}", self.base));
        let response = self.send(request.timeout(limit)).await?;
        let text = response
            .bytes()
            .await
            .map_err(|error| PveError::Unreachable(describe(&error)))?;
        let envelope: Envelope<T> = serde_json::from_slice(&text)
            .map_err(|error| PveError::Invalid(format!("{path}: {error}")))?;
        Ok(envelope.data)
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, PveError> {
        let request = request.header(AUTHORIZATION, self.authorization.clone());
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                return Err(match self.pin.refused() {
                    Some(found) => PveError::FingerprintMismatch { found },
                    None => PveError::Unreachable(describe(&error)),
                });
            }
        };
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let message = error_message(response).await;
        Err(match status.as_u16() {
            401 => PveError::Unauthorized,
            403 => PveError::Forbidden(message),
            status => PveError::Api { status, message },
        })
    }
}

/// Proxmox puts the reason in the status line, and details about parameters in the body.
async fn error_message(response: Response) -> String {
    let reason = response
        .extensions()
        .get::<ReasonPhrase>()
        .map(|reason| String::from_utf8_lossy(reason.as_bytes()).into_owned())
        .or_else(|| response.status().canonical_reason().map(str::to_owned))
        .unwrap_or_default();
    let body: Value = match response.bytes().await {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Value::Null,
    };
    let details: Vec<_> = body["errors"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, text)| format!("{name}: {}", text.as_str().unwrap_or_default().trim()))
        .collect();
    if details.is_empty() {
        reason
    } else {
        format!("{reason} {}", details.join(", "))
    }
}

pub(super) fn http_client(pin: &Arc<Pin>) -> Result<Client, PveError> {
    Client::builder()
        .tls_backend_preconfigured(pin.tls_config()?)
        .https_only(true)
        .no_proxy()
        .redirect(redirect::Policy::none())
        .timeout(TIMEOUT)
        // Shorter than the time between polls: a node that restarted has forgotten
        // the old connections, and each one would look like a failure.
        .pool_idle_timeout(Duration::from_secs(4))
        .build()
        .map_err(|error| PveError::Invalid(describe(&error)))
}

/// The most precise cause of a network error, without the address.
pub(super) fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "no answer in time".to_owned();
    }
    let mut cause: &dyn Error = error;
    while let Some(source) = cause.source() {
        cause = source;
    }
    cause.to_string()
}
