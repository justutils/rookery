//! Adding, editing and removing Proxmox servers.

use std::net::Ipv4Addr;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::nodes::{
    LAST_PREFIX, Node, SaveError, format_mac, is_group, is_node_name, parse_endpoint,
    parse_fingerprint, parse_mac, parse_token,
};
use crate::poller::NodeView;
use crate::power::PowerError;
use crate::pve::{
    Endpoint, Missing, PveClient, PveError, Token, missing_privileges, read_fingerprint,
};
use crate::state::Mode;

const OLDEST_VERSION: &[u32] = &[9, 1];

#[derive(Deserialize)]
pub struct Probe {
    host: String,
}

pub async fn probe(_: Admin, Body(body): Body<Probe>) -> Result<Json<Value>, ApiError> {
    let endpoint = parse_endpoint(&body.host).map_err(invalid("invalid_host"))?;
    let fingerprint = read_fingerprint(&endpoint).await;
    let fingerprint = fingerprint.map_err(|error| match error {
        PveError::Unreachable(_) => {
            let Endpoint { host, port } = &endpoint;
            let place = if host.contains(':') {
                format!("[{host}]:{port}")
            } else {
                format!("{host}:{port}")
            };
            ApiError::new(StatusCode::BAD_GATEWAY, "no_node_there", place)
        }
        error => error.into(),
    })?;
    Ok(Json(json!({
        "host": endpoint.host, "port": endpoint.port, "fingerprint": fingerprint,
    })))
}

pub async fn list(_: Admin, State(state): State<AppState>) -> Json<Vec<NodeView>> {
    Json(state.poller.snapshot())
}

#[derive(Deserialize)]
pub struct NodeInput {
    name: String,
    host: String,
    /// Present only when the administrator has just confirmed it.
    fingerprint: Option<String>,
    token_id: String,
    token_secret: Option<String>,
    mode: Mode,
    mac: Option<String>,
    broadcast: Option<Ipv4Addr>,
    #[serde(default)]
    hosts_panel: bool,
    /// Without these two, a new node gets the usual ones and a saved node keeps its own.
    api_prefix: Option<u16>,
    api_name: Option<String>,
    /// An empty one takes the node out of its group. Without it, a saved node stays in its own.
    group: Option<String>,
}

#[derive(Serialize)]
pub struct Saved {
    node: Node,
    missing_privileges: Vec<Missing>,
}

pub async fn create(
    _: Admin,
    State(state): State<AppState>,
    Body(input): Body<NodeInput>,
) -> Result<(StatusCode, Json<Saved>), ApiError> {
    let endpoint = parse_endpoint(&input.host).map_err(invalid("invalid_host"))?;
    let fingerprint = input.confirmed_fingerprint()?.ok_or_else(unconfirmed)?;
    let token = input.token(None)?;
    let fields = input.fields()?;
    let checked = check(&endpoint, &fingerprint, &token).await?;
    let node = Node {
        id: 0,
        name: fields.name,
        host: endpoint.host,
        port: endpoint.port,
        pve_node: checked.pve_node,
        fingerprint,
        token_id: token.id,
        mode: input.mode,
        mac: fields.mac,
        broadcast: input.broadcast,
        hosts_panel: input.hosts_panel,
        api_prefix: fields.api_prefix.unwrap_or(0),
        api_name: fields.api_name.flatten(),
        group: fields.group.flatten(),
    };
    let node = state.nodes.insert(node, token.secret).await?;
    state.poller.reload(node.id).await?;
    tracing::info!("server {} added", node.id);
    let saved = Saved {
        node,
        missing_privileges: checked.missing,
    };
    Ok((StatusCode::CREATED, Json(saved)))
}

pub async fn update(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Body(input): Body<NodeInput>,
) -> Result<Json<Saved>, ApiError> {
    let old = find(&state, id).await?;
    let endpoint = parse_endpoint(&input.host).map_err(invalid("invalid_host"))?;
    let confirmed = input.confirmed_fingerprint()?;
    let moved = (&endpoint.host, endpoint.port) != (&old.host, old.port);
    if moved && confirmed.is_none() {
        return Err(unconfirmed());
    }
    let fingerprint = confirmed.unwrap_or_else(|| old.fingerprint.clone());
    let new_secret = input.has_secret();
    if moved && !new_secret {
        // Otherwise an open session could send the saved secret to any address.
        return Err(refused(
            "secret_required",
            "Enter the token secret again to use another address",
        ));
    }
    let saved_token = Token {
        id: old.token_id.clone(),
        secret: state.nodes.secret(id).await?,
    };
    let token = input.token(Some(saved_token))?;
    let fields = input.fields()?;

    // A node that is off can still be renamed: it is contacted only when needed.
    let reconnect =
        moved || new_secret || fingerprint != old.fingerprint || token.id != old.token_id;
    let checked = if reconnect {
        check(&endpoint, &fingerprint, &token).await?
    } else {
        Checked {
            pve_node: old.pve_node,
            missing: Vec::new(),
        }
    };
    let node = Node {
        id,
        name: fields.name,
        host: endpoint.host,
        port: endpoint.port,
        pve_node: checked.pve_node,
        fingerprint,
        token_id: token.id,
        mode: input.mode,
        mac: fields.mac,
        broadcast: input.broadcast,
        hosts_panel: input.hosts_panel,
        api_prefix: fields.api_prefix.unwrap_or(old.api_prefix),
        api_name: fields.api_name.unwrap_or(old.api_name),
        group: fields.group.unwrap_or(old.group),
    };
    let node = state
        .nodes
        .update(node, new_secret.then_some(token.secret))
        .await?;
    state.poller.reload(id).await?;
    state.cache.forget(id);
    Ok(Json(Saved {
        node,
        missing_privileges: checked.missing,
    }))
}

pub async fn remove(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if state.upgrades.is_running(id) || state.checks.is_installing(id) {
        return Err((&PowerError::Updating).into());
    }
    if !state.nodes.delete(id).await? {
        return Err(anyhow::Error::from(SaveError::NotFound).into());
    }
    if let Err(error) = state.dashboard.remove_node(id).await {
        // The server is gone all the same. Its widgets say so and can be removed by hand.
        tracing::error!("cannot remove the widgets of server {id}: {error:#}");
    }
    state.poller.remove(id).await;
    state.jobs.remove_node(id);
    state.agents.remove_node(id);
    state.tokens.remove_node(id);
    state.roots.remove_node(id);
    state.checks.remove_node(id);
    state.upgrades.remove_node(id);
    state.cache.forget(id);
    tracing::info!("server {id} removed");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn find(state: &AppState, id: i64) -> Result<Node, ApiError> {
    let node = state.nodes.get(id).await?;
    node.ok_or_else(|| anyhow::Error::from(SaveError::NotFound).into())
}

struct Fields {
    name: String,
    mac: Option<String>,
    api_prefix: Option<u16>,
    /// The outer one says whether it was sent. An empty name removes it.
    api_name: Option<Option<String>>,
    group: Option<Option<String>>,
}

impl NodeInput {
    fn confirmed_fingerprint(&self) -> Result<Option<String>, ApiError> {
        let parsed = self.fingerprint.as_deref().map(parse_fingerprint);
        parsed.transpose().map_err(invalid("invalid_fingerprint"))
    }

    /// Whether a new secret was typed, on its own or together with the ID.
    fn has_secret(&self) -> bool {
        let typed = self.token_secret.as_deref().unwrap_or_default();
        !typed.trim().is_empty() || self.token_id.contains('=')
    }

    fn token(&self, saved: Option<Token>) -> Result<Token, ApiError> {
        if let Some(saved) = saved
            && !self.has_secret()
            && self.token_id.trim() == saved.id
        {
            return Ok(saved);
        }
        let secret = self.token_secret.as_deref().unwrap_or_default();
        let token = parse_token(&self.token_id, secret).map_err(invalid("invalid_token"))?;
        if token.id.starts_with("root@pam!") {
            return Err(refused(
                "root_token",
                "Rookery does not accept tokens of root@pam. Create a dedicated user",
            ));
        }
        Ok(token)
    }

    fn fields(&self) -> Result<Fields, ApiError> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
            return Err(refused("invalid_name", "Use a name of 1 to 60 characters"));
        }
        let mac = self.mac.as_deref().filter(|mac| !mac.trim().is_empty());
        let mac = mac
            .map(parse_mac)
            .transpose()
            .map_err(invalid("invalid_mac"))?;
        let prefixes = 1..=LAST_PREFIX;
        if self.api_prefix.is_some_and(|one| !prefixes.contains(&one)) {
            return Err(refused("invalid_prefix", "Use a prefix from 1 to 999"));
        }
        let api_name = self.api_name.as_deref().map(str::trim);
        if api_name.is_some_and(|name| !name.is_empty() && !is_node_name(name)) {
            return Err(refused(
                "invalid_api_name",
                "Use letters, digits and hyphens, with no hyphen at the ends",
            ));
        }
        let api_name = api_name.map(|name| (!name.is_empty()).then(|| name.to_owned()));
        let group = self.group.as_deref().map(str::trim);
        if group.is_some_and(|group| !group.is_empty() && !is_group(group)) {
            return Err(refused(
                "invalid_group",
                "Use a name of up to 60 characters, with no slash",
            ));
        }
        Ok(Fields {
            name: name.to_owned(),
            mac: mac.map(format_mac),
            api_prefix: self.api_prefix,
            api_name,
            group: group.map(|group| (!group.is_empty()).then(|| group.to_owned())),
        })
    }
}

struct Checked {
    pve_node: String,
    missing: Vec<Missing>,
}

/// Connects to the node and makes sure Rookery can manage it.
async fn check(endpoint: &Endpoint, fingerprint: &str, token: &Token) -> Result<Checked, ApiError> {
    let client = PveClient::new(endpoint.clone(), fingerprint, token.clone())?;
    let version = client.version().await?;
    if !version.is_at_least(OLDEST_VERSION) {
        return Err(refused(
            "unsupported_version",
            format!(
                "The node has Proxmox VE {}. Rookery needs {}.{} or newer",
                version.version, OLDEST_VERSION[0], OLDEST_VERSION[1]
            ),
        ));
    }
    let permissions = client.permissions().await?;
    // Without it Proxmox does not say whether the node is in a cluster.
    if !permissions.has("/", "Sys.Audit") {
        return Err(refused(
            "missing_audit",
            "The token needs the Sys.Audit privilege on /",
        ));
    }
    if let Some(cluster) = client.cluster_name().await? {
        return Err(refused(
            "cluster_member",
            format!(
                "The node belongs to the cluster {cluster}. Rookery manages only standalone nodes"
            ),
        ));
    }
    let pve_node = client.node_name().await?;
    let missing = missing_privileges(&permissions, &pve_node);
    Ok(Checked { pve_node, missing })
}

fn refused(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, message)
}

fn invalid(code: &'static str) -> impl Fn(String) -> ApiError {
    move |message| refused(code, message)
}

fn unconfirmed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "fingerprint_required",
        "Confirm the certificate of this address first",
    )
}
