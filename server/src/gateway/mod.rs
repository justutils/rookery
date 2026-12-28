//! The API that looks like the one of a Proxmox VE cluster made of all the nodes.
//!
//! A request goes through these steps: the token, the call, the node and the guest that
//! the address names, the permission, the parameters, and at last the node itself.

mod actions;
mod answer;
mod calls;
mod cluster;
pub mod ids;
mod privileges;
mod record;
mod tokens;

pub use calls::{CALLS, Call, Need};
pub use privileges::Privilege;
pub use record::{Entry, Record};
pub use tokens::{Grant, Place, Target, Token, TokenError, Tokens, is_token_name};

use std::collections::HashSet;

use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{Method, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map as Object, Value, json};
use tokio::sync::Semaphore;

pub(crate) use tokens::unescape;

use crate::AppState;
use crate::nodes::Node;
use crate::pve::{
    GuestId, GuestKind, PveClient, Raw, RawError, guest_path, into_config, is_snapshot_name,
};
use crate::state::View;
use answer::Answer;
use calls::Work;
use ids::Map;

const BASE: &str = "/api2";
/// Of what the record keeps of a request.
const LONGEST_NAME: usize = 64;
const MOST_NAMES: usize = 40;
/// Among which the ones of a token are looked for.
const MOST_TASKS: usize = 5000;
const LONGEST_BODY: usize = 64 * 1024;
const NOT_IN_SCHEMA: &str =
    "property is not defined in schema and the schema does not allow additional properties";
const CONFLICT: &str = "duplicate parameter (already defined in URI) with conflicting values!";
/// Wrong tokens that wait at the same time. The ones after these get their answer at once.
static WAITING: Semaphore = Semaphore::const_new(100);

type Params = Vec<(String, String)>;

/// A request that has passed the checks of its token and its address.
struct Ask<'a> {
    state: &'a AppState,
    token: Token,
    map: Map,
    call: &'static Call,
    /// For the calls of one node.
    node: Option<Node>,
    guest: Option<GuestId>,
    /// The name in the address of the node, with what is after it.
    path: String,
    /// The real one of the task in the address.
    upid: Option<String>,
    snapshot: Option<String>,
    params: Params,
}

/// Answers every request under `/api2`.
pub async fn serve(State(state): State<AppState>, request: Request) -> Response {
    match respond(&state, request).await {
        Ok(answer) | Err(answer) => answer.into_response(),
    }
}

async fn respond(state: &AppState, request: Request) -> Result<Answer, Answer> {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().strip_prefix(BASE);
    // Proxmox has other formats too, for its own pages.
    let path = path
        .and_then(|path| path.strip_prefix("/json"))
        .filter(|path| path.is_empty() || path.starts_with('/'));
    let path = path.ok_or_else(|| Answer::bare(501, "no such uri"))?;
    let token = enter(state, &parts).await?;

    let shown = tokens::unescape(path).unwrap_or_else(|| path.to_owned());
    let shown = if shown.is_empty() { "/" } else { &shown };
    let found = split(path).and_then(|parts_of| calls::find(&parts.method, &parts_of));
    let (call, places) = found.ok_or_else(|| {
        let text = format!("Method '{} {shown}' not implemented", parts.method);
        Answer::error(501, &text)
    })?;
    let body = to_bytes(body, LONGEST_BODY).await;
    let body = body.map_err(|_| Answer::bare(413, "Request Entity Too Large"))?;
    let nodes = state.nodes.list().await;
    let map = Map::new(nodes.map_err(|error| Answer::internal(&error))?);
    let params = read_params(&parts, &body, &places);
    if call.method == Method::GET {
        let ask = Ask::new(state, token, map, call, places, params?)?;
        return ask.answer().await;
    }
    // It goes on when the client closes, so every change has its trace.
    let state = state.clone();
    let change = tokio::spawn(async move {
        let mut entry = trace(&state, &token, &map, call, &places, params.as_ref().ok());
        let ask =
            params.and_then(|params| Ask::new(&state, token, map.clone(), call, places, params));
        let answer = match ask {
            Ok(ask) => ask.answer().await,
            Err(answer) => Err(answer),
        };
        let (Ok(shown) | Err(shown)) = &answer;
        let (message, data) = shown.outcome();
        entry.status = shown.status;
        entry.message = message.to_owned();
        let upid = data.and_then(|upid| map.upid_to_real(upid));
        entry.upid = upid.map(|(_, upid)| upid);
        tracing::info!(
            "API token {}: {} {}: {}",
            entry.token,
            entry.method,
            entry.call,
            entry.status
        );
        if let Err(error) = state.record.add(entry).await {
            tracing::error!("cannot record an action of the API: {error:#}");
        }
        answer
    });
    change
        .await
        .unwrap_or_else(|error| Err(Answer::internal(&error.into())))
}

/// What is known of a change before it happens.
fn trace(
    state: &AppState,
    token: &Token,
    map: &Map,
    call: &Call,
    places: &[(&str, String)],
    params: Option<&Params>,
) -> record::Entry {
    let place = |wanted: &str| {
        let found = places.iter().find(|(name, _)| *name == wanted);
        found.map(|(_, value)| value.as_str()).unwrap_or_default()
    };
    let node = map.node(place("node"));
    let vmid = node.and_then(|node| ids::to_real(node.api_prefix, place("vmid")));
    let guest = node.zip(vmid);
    let guest = guest.and_then(|(node, vmid)| state.guests.get(node.id, vmid).ok());
    let mut options: Vec<_> = params
        .into_iter()
        .flatten()
        .map(|(name, _)| name.chars().take(LONGEST_NAME).collect())
        .take(MOST_NAMES)
        .collect();
    options.dedup();
    record::Entry {
        time: state.clock.now(),
        token_id: token.id,
        token: token.name.clone(),
        method: call.method.to_string(),
        call: call.path.to_owned(),
        node: place("node").chars().take(LONGEST_NAME).collect(),
        node_id: node.map(|node| node.id),
        vmid,
        guest: guest.map(|guest| guest.status.name).unwrap_or_default(),
        options,
        status: 0,
        message: String::new(),
        upid: None,
    }
}

/// The token of the request. Without a good one, the answer comes late.
async fn enter(state: &AppState, parts: &Parts) -> Result<Token, Answer> {
    let header = parts.headers.get(header::AUTHORIZATION);
    let header = header
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if let Some(token) = state.tokens.check(header, state.clock.now()).await {
        return Ok(token);
    }
    if let Ok(_waiting) = WAITING.try_acquire() {
        tokio::time::sleep(state.config.timing.wrong_token).await;
    }
    let text = if header.contains("PVEAPIToken") {
        "invalid token value!"
    } else {
        "No ticket"
    };
    Err(Answer::bare(401, text))
}

/// The parts of an address. There are none if one of them could mean something else later.
fn split(path: &str) -> Option<Vec<String>> {
    let path = path.trim_matches('/');
    if path.is_empty() {
        return Some(Vec::new());
    }
    path.split('/')
        .map(|part| {
            let part = tokens::unescape(part)?;
            let strange = |c: char| c == '/' || c == '\\' || c.is_control();
            let bad = part.is_empty() || part == "." || part == ".." || part.contains(strange);
            (!bad).then_some(part)
        })
        .collect()
}

/// The parameters of the body and of the address, without those that the address has already.
fn read_params(parts: &Parts, body: &[u8], places: &[(&str, String)]) -> Result<Params, Answer> {
    let bad = || Answer::error(400, "Bad Request");
    let mut params = Params::new();
    let mut add = |new: Params| {
        // As in Proxmox, those of the address win.
        params.retain(|(name, _)| !new.iter().any(|(other, _)| other == name));
        params.extend(new);
    };
    if parts.method == Method::POST || parts.method == Method::PUT {
        let kind = parts.headers.get(header::CONTENT_TYPE);
        let kind = kind
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or_default().trim();
        if kind.eq_ignore_ascii_case("application/json") && !body.is_empty() {
            add(from_json(body).ok_or_else(bad)?);
        } else {
            let text = std::str::from_utf8(body).map_err(|_| bad())?;
            add(from_form(text).ok_or_else(bad)?);
        }
    }
    add(from_form(parts.uri.query().unwrap_or_default()).ok_or_else(bad)?);
    let mut errors = Object::new();
    params.retain(|(name, value)| {
        let Some((_, place)) = places.iter().find(|(place, _)| place == name) else {
            return true;
        };
        if place != value {
            errors.insert(name.clone(), json!(CONFLICT));
        }
        false
    });
    if errors.is_empty() {
        Ok(params)
    } else {
        Err(Answer::wrong_all(errors))
    }
}

fn from_form(text: &str) -> Option<Params> {
    let pairs = text.split(['&', ';']).filter(|pair| !pair.is_empty());
    pairs
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let read = |text: &str| tokens::unescape(&text.replace('+', " "));
            Some((read(name)?, read(value)?))
        })
        .collect()
}

fn from_json(body: &[u8]) -> Option<Params> {
    let object: Object<String, Value> = serde_json::from_slice(body).ok()?;
    let mut params = Params::new();
    for (name, value) in object {
        let values = match value {
            Value::Array(values) => values,
            Value::Null => continue,
            value => vec![value],
        };
        for value in values {
            let text = match value {
                Value::String(text) => text,
                Value::Bool(yes) => u8::from(yes).to_string(),
                Value::Number(number) => number.to_string(),
                _ => return None,
            };
            params.push((name.clone(), text));
        }
    }
    Some(params)
}

impl<'a> Ask<'a> {
    /// Finds what the address names and checks the permission for it.
    fn new(
        state: &'a AppState,
        token: Token,
        map: Map,
        call: &'static Call,
        places: Vec<(&'static str, String)>,
        params: Params,
    ) -> Result<Ask<'a>, Answer> {
        let place = |wanted: &str| {
            let mut places = places.iter();
            places
                .find(|(name, _)| *name == wanted)
                .map(|(_, value)| value.as_str())
        };
        let node_name = place("node").unwrap_or_default();
        let node = map.node(node_name).cloned();
        let id = place("vmid").unwrap_or_default();
        let (kind_name, kind) = if call.path.contains("/lxc/") {
            ("lxc", GuestKind::Container)
        } else {
            ("qemu", GuestKind::Vm)
        };
        let vmid = node
            .as_ref()
            .and_then(|node| ids::to_real(node.api_prefix, id));
        let guest = vmid.map(|vmid| GuestId { kind, vmid });

        // A name or an ID that does not exist needs what the whole place around it needs.
        // So the answer says nothing about what exists to those who cannot see it.
        let target = match (&node, guest) {
            _ if matches!(call.need, Need::Everywhere(_)) => Target::Everything,
            (None, _) => Target::Everything,
            (Some(node), None) => Target::Node(node.id),
            (Some(node), Some(guest)) => Target::Guest(node.id, guest.vmid),
        };
        let needed = call.need.privileges();
        let may = |privilege: &Privilege| token.may(*privilege, target, &state.guests);
        if !needed.is_empty() && !needed.iter().any(may) {
            let path = match call.need {
                Need::Guest(_) => format!("/vms/{id}"),
                Need::Node(_) => format!("/nodes/{node_name}"),
                _ => "/".to_owned(),
            };
            let names: Vec<_> = needed.iter().map(|one| one.name()).collect();
            return Err(Answer::forbidden(&path, &names.join("|")));
        }

        if call.path.contains("{node}") && node.is_none() {
            let text = format!(
                "hostname lookup '{node_name}' failed - failed to get address info for: \
                 {node_name}: Name or service not known\n"
            );
            return Err(Answer::error(500, &text));
        }
        let mut errors = Object::new();
        for (name, _) in &params {
            if !call.params.contains(&name.as_str()) {
                actions::not_served(&mut errors, name);
            }
        }
        if !id.is_empty() {
            match id.parse::<i64>() {
                Err(_) => {
                    let text = format!("type check ('integer') failed - got '{id}'");
                    errors.insert("vmid".into(), json!(text));
                }
                Ok(number) if number < 100 => {
                    let text = "value must have a minimum value of 100";
                    errors.insert("vmid".into(), json!(text));
                }
                Ok(_) => {}
            }
        }
        if place("snapname").is_some_and(|name| !is_snapshot_name(name)) {
            errors.insert(
                "snapname".into(),
                json!("invalid format - invalid configuration ID"),
            );
        }
        let mut path = String::new();
        let mut real_upid = None;
        if let Some(node) = &node {
            let upid = place("upid").map(|upid| map.upid_to_real(upid));
            real_upid = upid.flatten().filter(|(id, _)| *id == node.id);
            let upid = real_upid.as_ref();
            let upid = upid.and_then(|(_, upid)| crate::pve::task_path(upid).ok());
            if place("upid").is_some() && upid.is_none() {
                errors.insert("upid".into(), json!("no such task"));
            }
            for part in call.path[1..].split('/') {
                path.push('/');
                path.push_str(&match part {
                    "{node}" => node.pve_node.clone(),
                    "{vmid}" => vmid.unwrap_or_default().to_string(),
                    "{upid}" => upid.clone().unwrap_or_default(),
                    "{snapname}" => place("snapname").unwrap_or_default().to_owned(),
                    part => part.to_owned(),
                });
            }
        }
        if !errors.is_empty() {
            return Err(Answer::wrong_all(errors));
        }
        if !id.is_empty() && guest.is_none() {
            return Err(Answer::no_guest(node_name, kind_name, id));
        }
        let snapshot = place("snapname").map(str::to_owned);
        Ok(Ask {
            state,
            token,
            map,
            call,
            node,
            guest,
            path,
            upid: real_upid.map(|(_, upid)| upid),
            snapshot,
            params,
        })
    }

    fn may(&self, privilege: Privilege, target: Target) -> bool {
        self.token.may(privilege, target, &self.state.guests)
    }

    /// Asks the node who has the ID now, when a permission is for that guest alone. Another
    /// guest can have taken it since the last list.
    async fn confirm(&self, node: &Node, guest: GuestId) -> Result<(), Answer> {
        if !self.token.names(node.id, guest.vmid) {
            return Ok(());
        }
        let path = format!("{}/config", guest_path(&node.pve_node, guest));
        let current = [("current".to_owned(), "1".to_owned())];
        let mut body = self.send(node, &Method::GET, &path, &current).await?;
        let options = serde_json::from_value(body["data"].take());
        let options = options.map_err(|_| Answer::error(500, "internal error\n"))?;
        let config = into_config(options);
        self.state.guests.confirm(node.id, guest, &config);
        let needed = self.call.need.privileges();
        let target = Target::Guest(node.id, guest.vmid);
        if needed.is_empty() || needed.iter().any(|one| self.may(*one, target)) {
            return Ok(());
        }
        let id = ids::to_api(node.api_prefix, guest.vmid).unwrap_or_default();
        let names: Vec<_> = needed.iter().map(|one| one.name()).collect();
        Err(Answer::forbidden(&format!("/vms/{id}"), &names.join("|")))
    }

    async fn answer(self) -> Result<Answer, Answer> {
        let Some(node) = &self.node else {
            return self.of_cluster().await;
        };
        if let Some(guest) = self.guest {
            self.confirm(node, guest).await?;
        }
        let here = Target::Node(node.id);
        match self.call.work {
            Work::Pass => Ok(Answer::body(self.pass(node, &self.params).await?)),
            Work::Translate => {
                let mut body = self.pass(node, &self.params).await?;
                self.translate(node, &mut body["data"]);
                Ok(Answer::body(body))
            }
            Work::Storages if !self.may(Privilege::DatastoreAudit, here) => {
                Ok(Answer::data(json!([])))
            }
            Work::Storages => Ok(Answer::body(self.pass(node, &self.params).await?)),
            Work::Guests => {
                let mut body = self.pass(node, &self.params).await?;
                self.keep(&mut body, |entry| {
                    let vmid = number(&entry["vmid"]);
                    vmid.is_some_and(|vmid| {
                        ids::to_api(node.api_prefix, vmid).is_some()
                            && self.may(Privilege::VmAudit, Target::Guest(node.id, vmid))
                    })
                });
                self.translate_all(node, &mut body);
                Ok(Answer::body(body))
            }
            Work::Tasks => self.tasks(node).await,
            Work::Task => {
                let own = async || {
                    let own = self.own_tasks(node).await?;
                    Ok(self.upid.as_ref().is_some_and(|upid| own.contains(upid)))
                };
                if !self.may(Privilege::SysAudit, here) && !own().await? {
                    let path = format!("/nodes/{}", node.name_in_api());
                    return Err(Answer::forbidden(&path, "Sys.Audit"));
                }
                let mut body = self.pass(node, &self.params).await?;
                self.translate(node, &mut body["data"]);
                // The lines of a log.
                for line in body["data"].as_array_mut().into_iter().flatten() {
                    if let Some(text) = line["t"].as_str() {
                        line["t"] = json!(ids::log_to_api(node, text));
                    }
                }
                Ok(Answer::body(body))
            }
            Work::Power(_)
            | Work::CreateSnapshot
            | Work::RollBack
            | Work::DeleteSnapshot
            | Work::Config
            | Work::NodeCommand => self.act(node).await,
            Work::Version
            | Work::Nodes
            | Work::Resources
            | Work::ClusterStatus
            | Work::Permissions => self.of_cluster().await,
        }
    }

    /// The tasks that this token started.
    async fn own_tasks(&self, node: &Node) -> Result<HashSet<String>, Answer> {
        let own = self.state.record.tasks(self.token.id, node.id).await;
        own.map_err(|error| Answer::internal(&error))
    }

    async fn tasks(&self, node: &Node) -> Result<Answer, Answer> {
        let mut params = self.params.clone();
        let all = self.may(Privilege::SysAudit, Target::Node(node.id));
        let own = if all {
            HashSet::new()
        } else {
            self.own_tasks(node).await?
        };
        if !all && own.is_empty() {
            return Ok(Answer::body(json!({ "data": [], "total": 0 })));
        }
        // The node counts the tasks of everyone, so the choice of the page is made here.
        let page = |name: &str, usual: usize| {
            let found = self.params.iter().find(|(one, _)| one == name);
            found.map_or(Some(usual), |(_, value)| value.parse().ok())
        };
        let page = if all {
            None
        } else {
            page("start", 0).zip(page("limit", 50))
        };
        if page.is_some() {
            params.retain(|(name, _)| name != "start" && name != "limit");
            params.push(("limit".into(), MOST_TASKS.to_string()));
        }
        if let Some((_, id)) = params.iter_mut().find(|(name, _)| name == "vmid") {
            // The guests of the other nodes have no tasks here.
            let Some(vmid) = ids::to_real(node.api_prefix, id) else {
                return Ok(Answer::body(json!({ "data": [], "total": 0 })));
            };
            *id = vmid.to_string();
        }
        let mut body = self.pass(node, &params).await?;
        self.keep(&mut body, |entry| {
            let upid = entry["upid"].as_str().unwrap_or_default();
            (all || own.contains(upid)) && self.map.upid_to_api(node, upid).is_some()
        });
        if let Some(((start, limit), list)) = page.zip(body["data"].as_array_mut()) {
            let total = list.len();
            *list = list.drain(..).skip(start).take(limit).collect();
            body["total"] = json!(total);
        }
        self.translate_all(node, &mut body);
        Ok(Answer::body(body))
    }

    /// Sends the call to its node. Returns the whole body of a good answer.
    async fn pass(&self, node: &Node, params: &[(String, String)]) -> Result<Value, Answer> {
        self.send(node, &self.call.method, &self.path, params).await
    }

    async fn send(
        &self,
        node: &Node,
        method: &Method,
        path: &str,
        params: &[(String, String)],
    ) -> Result<Value, Answer> {
        if self.is_off(node) {
            return Err(Answer::error(595, "No route to host"));
        }
        let client = self.client(node).await?;
        let raw = client.raw(method.clone(), path, params).await;
        self.read(node, raw)
    }

    /// The body of a good answer, or the error as the client may see it.
    fn read(&self, node: &Node, raw: Result<Raw, RawError>) -> Result<Value, Answer> {
        let raw = raw.map_err(|RawError { status, message }| Answer::error(status, &message))?;
        if raw.status == 200 {
            return Ok(raw.body);
        }
        if raw.status == 401 {
            // It is the token of the node that is wrong, not the one of the client.
            return Err(Answer::error(500, "authentication failure\n"));
        }
        let vmid = self.guest.map(|guest| guest.vmid);
        let shown = |text: &str| ids::text_to_api(node, vmid, text);
        let message = raw.body["message"].as_str().unwrap_or(&raw.reason);
        let mut answer = Answer::error(raw.status, &shown(message));
        if let Some(errors) = raw.body["errors"].as_object() {
            let errors = errors.iter().map(|(name, text)| {
                let text = text.as_str().map(|text| json!(shown(text)));
                (name.clone(), text.unwrap_or_default())
            });
            answer = answer.with_errors(errors.collect());
        }
        Err(answer)
    }

    async fn client(&self, node: &Node) -> Result<PveClient, Answer> {
        let client = self.state.nodes.client(node.id).await;
        client.map_err(|error| Answer::internal(&error))
    }

    /// Whether Rookery already knows that the node does not answer.
    fn is_off(&self, node: &Node) -> bool {
        use crate::state::ErrorReason;
        let views = self.state.poller.snapshot();
        let view = views.iter().find(|one| one.node.id == node.id);
        view.is_some_and(|one| {
            matches!(
                one.view,
                View::Off | View::StoppedByUser | View::Error(ErrorReason::Unreachable)
            )
        })
    }

    /// Keeps the entries of a list that the token may see.
    fn keep(&self, body: &mut Value, wanted: impl Fn(&Value) -> bool) {
        let Some(list) = body["data"].as_array_mut() else {
            return;
        };
        let before = list.len();
        list.retain(wanted);
        let gone = before - list.len();
        if let Some(total) = body["total"].as_u64() {
            body["total"] = json!(total.saturating_sub(gone as u64));
        }
    }

    fn translate_all(&self, node: &Node, body: &mut Value) {
        for entry in body["data"].as_array_mut().into_iter().flatten() {
            self.translate(node, entry);
        }
    }

    /// Changes the names and the IDs in the fields where Proxmox puts them. A number stays
    /// a number and a text stays a text.
    fn translate(&self, node: &Node, entry: &mut Value) {
        let Some(entry) = entry.as_object_mut() else {
            return;
        };
        let to_api = |value: &Value| {
            let id = ids::to_api(node.api_prefix, number(value)?)?;
            Some(if value.is_string() {
                json!(id.to_string())
            } else {
                json!(id)
            })
        };
        let name = node.name_in_api();
        if let Some(id) = entry.get("vmid").and_then(to_api) {
            entry.insert("vmid".into(), id);
        }
        if entry.contains_key("node") {
            entry.insert("node".into(), json!(name));
        }
        if let Some(nodes) = entry.get_mut("nodes").and_then(Value::as_array_mut) {
            for one in nodes.iter_mut().filter(|one| **one == node.pve_node) {
                *one = json!(name);
            }
        }
        let upid = entry.get("upid").and_then(Value::as_str);
        let new = upid.and_then(|upid| self.map.upid_to_api(node, upid));
        let id = match (&new, entry.get("id").and_then(Value::as_str)) {
            // The ID of a task is the one inside its long ID.
            (Some(upid), Some(_)) => upid.split(':').nth(6).map(str::to_owned),
            (None, Some(id)) => match id.split_once('/') {
                Some((kind @ ("lxc" | "qemu"), id)) => {
                    let id = to_api(&json!(id));
                    id.and_then(|id| Some(format!("{kind}/{}", id.as_str()?)))
                }
                Some(("node", _)) => Some(format!("node/{name}")),
                Some(("storage", rest)) => {
                    let storage = rest.split_once('/').map(|(_, storage)| storage);
                    storage.map(|storage| format!("storage/{name}/{storage}"))
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(upid) = new {
            entry.insert("upid".into(), json!(upid));
        }
        if let Some(id) = id {
            entry.insert("id".into(), json!(id));
        }
    }
}

/// Proxmox writes some numbers as text.
fn number(value: &Value) -> Option<u32> {
    match value {
        Value::String(text) => text.parse().ok(),
        value => value.as_u64()?.try_into().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_split() {
        let parts = |path| split(path).map(|parts| parts.join("|"));
        assert_eq!(
            parts("/nodes/node-a/lxc").as_deref(),
            Some("nodes|node-a|lxc")
        );
        assert_eq!(parts("/nodes/").as_deref(), Some("nodes"));
        assert_eq!(
            parts("/tasks/UPID%3Aa%40pve").as_deref(),
            Some("tasks|UPID:a@pve")
        );
        for bad in [
            "/a/../b",
            "/a/%2e%2e/b",
            "/a%2Fb",
            "/a//b",
            "/a/%5C",
            "/a/%0a",
            "/a/%zz",
            "/a/%2",
        ] {
            assert_eq!(parts(bad), None, "{bad}");
        }
    }

    #[test]
    fn bodies_are_read() {
        let form = from_form("a=1+2&b=%26%3D&c&d=x;e=y").unwrap();
        let form: Vec<_> = form.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(
            form,
            [("a", "1 2"), ("b", "&="), ("c", ""), ("d", "x"), ("e", "y")]
        );
        let json = from_json(br#"{"a":true,"b":5,"c":["x","y"],"d":null}"#).unwrap();
        let json: Vec<_> = json.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(json, [("a", "1"), ("b", "5"), ("c", "x"), ("c", "y")]);
        assert_eq!(from_json(b"[1]"), None);
        assert_eq!(from_json(br#"{"a":{"b":1}}"#), None);
    }
}
