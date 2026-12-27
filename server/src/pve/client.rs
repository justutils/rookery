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
use super::types::{ClusterEntry, GuestEntry};
use super::{Endpoint, Guest, GuestKind, NodeStatus, Permissions, PveError, Token, Version};

const TIMEOUT: Duration = Duration::from_secs(5);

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
        let mut guests = Vec::new();
        for (path, kind) in [("qemu", GuestKind::Vm), ("lxc", GuestKind::Container)] {
            let entries: Vec<GuestEntry> = self.get(&format!("/nodes/{node}/{path}")).await?;
            let running = entries
                .into_iter()
                .filter(|entry| entry.status == "running" && !entry.template);
            guests.extend(running.map(|entry| Guest {
                vmid: entry.vmid,
                name: entry.name.unwrap_or_default(),
                kind,
            }));
        }
        guests.sort_by_key(|guest| guest.vmid);
        Ok(guests)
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
        let response = self
            .send(self.http.get(format!("{}{path}", self.base)))
            .await?;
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
