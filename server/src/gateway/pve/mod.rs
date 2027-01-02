//! The format of Proxmox VE: all the nodes as one cluster. The IDs of the guests have the
//! prefix of their node, so each one is unique.

pub mod ids;

use std::net::IpAddr;

use axum::http::Method;
use serde_json::{Map as Object, Value, json};

use super::answer::Answer;
use super::core::calls::{self, CALLS, Call, Places, Work};
use super::core::{Ask, Asked, Fault, Where, keep, number};
use super::{Named, Params, Privilege, Target, Token};
use crate::AppState;
use crate::jobs::Action;
use crate::nodes::Node;
use crate::pve::{GuestId, GuestKind};
use ids::Map;

/// A served call, with what its address names.
pub struct Found {
    call: &'static Call,
    places: Places<'static>,
    map: Map,
    node: Option<Node>,
    vmid: Option<u32>,
}

impl Found {
    pub fn new(nodes: Vec<Node>, method: &Method, parts: &[String]) -> Option<Found> {
        let served = CALLS.iter().filter(|call| call.method == *method);
        let mut served = served.filter_map(|call| Some((call, calls::places(call.path, parts)?)));
        let (call, places) = served.next()?;
        let mut found = Found {
            call,
            places,
            map: Map::new(nodes),
            node: None,
            vmid: None,
        };
        found.node = found.map.node(found.place("node")).cloned();
        let node = found.node.as_ref();
        found.vmid = node.and_then(|node| ids::to_real(node.api_prefix, found.place("vmid")));
        Some(found)
    }

    pub fn places(&self) -> &Places<'static> {
        &self.places
    }

    pub fn named(&self) -> Named {
        Named {
            method: self.call.method.clone(),
            call: self.call.path,
            name: self.place("node").to_owned(),
            node: self.node.clone(),
            vmid: self.vmid,
        }
    }

    /// The text at a place of the address. Empty if the call has no such place.
    fn place(&self, wanted: &str) -> &str {
        self.find(wanted).unwrap_or_default()
    }

    fn find(&self, wanted: &str) -> Option<&str> {
        let found = self.places.iter().find(|(name, _)| *name == wanted);
        found.map(|(_, value)| value.as_str())
    }

    pub async fn answer(
        &self,
        state: &AppState,
        token: Token,
        params: Result<Params, Fault>,
    ) -> Answer {
        let answer = match params {
            Ok(params) => self.ask(state, token, params).await,
            Err(fault) => Err(fault),
        };
        answer.unwrap_or_else(|fault| self.fault(fault))
    }

    async fn ask(
        &self,
        state: &AppState,
        token: Token,
        mut params: Params,
    ) -> Result<Answer, Fault> {
        // The guests of the other nodes have no tasks here.
        let mut nothing = false;
        if let (Work::Tasks, Some(node)) = (self.call.work, &self.node)
            && let Some((_, id)) = params.iter_mut().find(|(name, _)| name == "vmid")
        {
            match ids::to_real(node.api_prefix, id) {
                Some(vmid) => *id = vmid.to_string(),
                None => nothing = true,
            }
        }
        let upid = self.map.upid_to_real(self.place("upid"));
        let upid = upid.filter(|(id, _)| self.node.as_ref().is_some_and(|node| node.id == *id));
        let asked = Asked {
            node: self.node.clone(),
            vmid: self.vmid,
            upid: upid.map(|(_, upid)| upid),
            snapshot: self.find("snapname").map(str::to_owned),
            wrong: self.wrong(),
            params: params.clone(),
        };
        let ask = Ask::new(state, token, self.call, asked)?;
        if nothing {
            return Ok(Answer::body(json!({ "data": [], "total": 0 })));
        }
        match (self.call.work, &self.node) {
            (Work::Version, _) => self.version(&ask).await,
            (Work::Nodes, _) => Ok(self.nodes(&ask).await),
            (Work::Resources, _) => self.resources(&ask, &params).await,
            (Work::ClusterStatus, _) => Ok(self.status(&ask)),
            (Work::Permissions, _) => Ok(self.permissions(&ask)),
            (_, Some(node)) => Ok(self.show(node, ask.one().await?)),
            (_, None) => Err(Fault::NoNode),
        }
    }

    fn wrong(&self) -> Object<String, Value> {
        let mut errors = Object::new();
        let id = self.place("vmid");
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
        errors
    }

    /// A good answer of a node, with the names and the IDs of this format.
    fn show(&self, node: &Node, mut body: Value) -> Answer {
        let mut started = None;
        match self.call.work {
            Work::Translate => translate(node, &mut body["data"]),
            Work::Guests | Work::Tasks => {
                // A guest whose ID is too large is not in this format.
                keep(&mut body, |entry| {
                    let guest = number(&entry["vmid"]);
                    let guest = guest.and_then(|vmid| ids::to_api(node.api_prefix, vmid));
                    let task = entry["upid"].as_str();
                    guest.is_some()
                        || task.is_some_and(|upid| ids::upid_to_api(node, upid).is_some())
                });
                for entry in body["data"].as_array_mut().into_iter().flatten() {
                    translate(node, entry);
                }
            }
            Work::Task => {
                translate(node, &mut body["data"]);
                // The lines of a log.
                for line in body["data"].as_array_mut().into_iter().flatten() {
                    if let Some(text) = line["t"].as_str() {
                        line["t"] = json!(ids::log_to_api(node, text));
                    }
                }
            }
            Work::Power(_)
            | Work::CreateSnapshot
            | Work::RollBack
            | Work::DeleteSnapshot
            | Work::Config => {
                let upid = body["data"].as_str();
                started = upid.map(str::to_owned);
                if let Some(upid) = upid.and_then(|upid| ids::upid_to_api(node, upid)) {
                    body["data"] = json!(upid);
                }
            }
            _ => {}
        }
        let mut answer = Answer::body(body);
        answer.upid = started;
        answer
    }

    /// The oldest version, so that nobody expects more than every node has.
    async fn version(&self, ask: &Ask<'_>) -> Result<Answer, Fault> {
        let answers = ask.each(self.map.served()).await;
        let versions = answers.into_iter().filter_map(|(_, data)| data?.pop());
        let oldest = versions.min_by_key(|data| {
            let text = data["version"].as_str().unwrap_or_default();
            let numbers = text
                .split(['.', '-', '~'])
                .map_while(|one| one.parse().ok());
            numbers.collect::<Vec<u32>>()
        });
        let oldest = oldest.ok_or(Fault::Off)?;
        Ok(Answer::data(oldest))
    }

    async fn nodes(&self, ask: &Ask<'_>) -> Answer {
        let mut list = Vec::new();
        for (node, data) in ask.each(self.map.served()).await {
            list.push(match data.and_then(|mut data| data.pop()) {
                Some(mut entry) => {
                    translate(node, &mut entry);
                    entry
                }
                None => {
                    let mut entry = offline(node);
                    entry["ssl_fingerprint"] = json!(node.fingerprint);
                    entry
                }
            });
        }
        Answer::data(json!(list))
    }

    async fn resources(&self, ask: &Ask<'_>, params: &Params) -> Result<Answer, Fault> {
        let wanted = params.first().map(|(_, value)| value.as_str());
        let kinds: &[&str] = match wanted {
            None => &["qemu", "lxc", "node", "storage"],
            Some("vm") => &["qemu", "lxc"],
            Some("node") => &["node"],
            Some("storage") => &["storage"],
            Some("sdn") => return Ok(Answer::data(json!([]))),
            Some(other) => {
                let text = format!(
                    "value '{other}' does not have a value in the enumeration \
                     'vm, storage, node, sdn'"
                );
                return Err(Fault::wrong("type", &text));
            }
        };
        let mut list = Vec::new();
        for (node, data) in ask.each(self.map.served()).await {
            match data {
                Some(entries) => list.extend(entries.into_iter().filter_map(|mut entry| {
                    if let Some(vmid) = number(&entry["vmid"]) {
                        ids::to_api(node.api_prefix, vmid)?;
                    }
                    translate(node, &mut entry);
                    Some(entry)
                })),
                None => list.extend(last_known(ask, node)),
            }
        }
        list.retain(|entry| kinds.iter().any(|kind| entry["type"] == *kind));
        Ok(Answer::data(json!(list)))
    }

    fn status(&self, ask: &Ask<'_>) -> Answer {
        let nodes: Vec<_> = self.map.served().collect();
        // Proxmox marks the node that answers. The first one that is on stands for it.
        let local = nodes.iter().position(|node| !ask.is_off(node));
        let mut list = vec![json!({
            "type": "cluster", "id": "cluster", "name": "rookery", "nodes": nodes.len(),
            "version": 1, "quorate": 1,
        })];
        for (place, node) in nodes.iter().enumerate() {
            let name = node.name_in_api();
            let mut entry = json!({
                "type": "node", "id": format!("node/{name}"), "name": name,
                "nodeid": node.api_prefix, "local": u8::from(local == Some(place)),
                "online": u8::from(!ask.is_off(node)), "level": "",
            });
            if node.host.parse::<IpAddr>().is_ok() {
                entry["ip"] = json!(node.host);
            }
            list.push(entry);
        }
        Answer::data(json!(list))
    }

    /// The permissions of the token itself, on every place where it has some.
    fn permissions(&self, ask: &Ask<'_>) -> Answer {
        let mut places = vec![
            ("/".to_owned(), Target::Everything),
            ("/nodes".to_owned(), Target::Everything),
            ("/storage".to_owned(), Target::Everything),
            ("/vms".to_owned(), Target::Everything),
        ];
        for node in self.map.served() {
            let path = format!("/nodes/{}", node.name_in_api());
            places.push((path, Target::Node(node.id)));
            for guest in ask.known(node) {
                if let Some(id) = ids::to_api(node.api_prefix, guest.vmid) {
                    places.push((format!("/vms/{id}"), Target::Guest(node.id, guest.vmid)));
                }
            }
        }
        let mut answer = Object::new();
        for (path, target) in places {
            let held = ask.held(target).into_iter();
            let held: Object<_, _> = held.map(|one| (one.name().to_owned(), json!(1))).collect();
            if !held.is_empty() {
                answer.insert(path, Value::Object(held));
            }
        }
        Answer::data(Value::Object(answer))
    }

    /// The words of Proxmox for what went wrong.
    fn fault(&self, fault: Fault) -> Answer {
        let (name, id) = (self.place("node"), self.place("vmid"));
        match fault {
            Fault::Unreadable => Answer::error(400, "Bad Request"),
            Fault::Forbidden { place, privileges } => {
                let path = match place {
                    Where::Everywhere => "/".to_owned(),
                    Where::Node => format!("/nodes/{name}"),
                    Where::Guest => format!("/vms/{id}"),
                };
                let names: Vec<_> = privileges.iter().map(|one| one.name()).collect();
                let names = names.join("|");
                Answer::error(403, &format!("Permission check failed ({path}, {names})\n"))
            }
            Fault::Wrong(errors) => {
                Answer::error(400, "Parameter verification failed.\n").with_errors(errors)
            }
            Fault::NoNode => {
                let text = format!(
                    "hostname lookup '{name}' failed - failed to get address info for: \
                     {name}: Name or service not known\n"
                );
                Answer::error(500, &text)
            }
            Fault::NoGuest => {
                let containers = self.call.path.contains("/lxc/");
                let kind = if containers { "lxc" } else { "qemu" };
                // Proxmox reads the configuration of a guest from this file.
                let file = format!("nodes/{name}/{kind}/{id}.conf");
                Answer::error(
                    500,
                    &format!("Configuration file '{file}' does not exist\n"),
                )
            }
            Fault::Off => Answer::error(595, "No route to host"),
            Fault::Lost { status, message } => Answer::error(status, &message),
            Fault::Node {
                status,
                message,
                errors,
            } => {
                let node = self.node.as_ref();
                let shown = |text: &str| match node {
                    Some(node) => ids::text_to_api(node, self.vmid, text),
                    None => text.to_owned(),
                };
                let answer = Answer::error(status, &shown(&message));
                let Some(errors) = errors else {
                    return answer;
                };
                let errors = errors.into_iter().map(|(name, text)| {
                    let text = text.as_str().map(|text| json!(shown(text)));
                    (name, text.unwrap_or_default())
                });
                answer.with_errors(errors.collect())
            }
            Fault::NodeToken => Answer::error(500, "authentication failure\n"),
            Fault::Locked { guest, running } => Answer::error(500, &locked(guest, running, id)),
            Fault::Updating => Answer::error(500, "the node is installing updates\n"),
            Fault::GuestUpdating => Answer::error(500, "a guest is installing updates\n"),
            Fault::Busy => Answer::error(500, "the node is already shutting down\n"),
            Fault::Internal(error) => internal(&error),
        }
    }
}

pub fn no_call(method: &Method, path: &str) -> Answer {
    Answer::error(501, &format!("Method '{method} {path}' not implemented"))
}

pub fn internal(error: &anyhow::Error) -> Answer {
    tracing::error!("API: {error:#}");
    Answer::error(500, "internal error\n")
}

/// What Proxmox says while another action holds a guest.
pub fn locked(guest: GuestId, running: Action, id: &str) -> String {
    let lock = match running {
        Action::SnapshotCreate => Some("snapshot"),
        Action::SnapshotRollback => Some("rollback"),
        Action::SnapshotDelete => Some("snapshot-delete"),
        Action::Create => Some("create"),
        Action::Clone => Some("clone"),
        Action::Delete => Some("destroyed"),
        // The word of Proxmox while it saves the RAM.
        Action::Hibernate => Some("suspending"),
        Action::DiskAdd | Action::DiskGrow | Action::Update => None,
        Action::Reset | Action::Pause | Action::Resume => None,
        Action::Start | Action::Shutdown | Action::Stop | Action::Reboot => None,
    };
    let (kind, file) = match guest.kind {
        GuestKind::Container => ("CT", format!("/run/lock/lxc/pve-config-{id}.lock")),
        GuestKind::Vm => ("VM", format!("/var/lock/qemu-server/lock-{id}.conf")),
    };
    match lock {
        Some(lock) => format!("{kind} is locked ({lock})\n"),
        None => format!("can't lock file '{file}' - got timeout\n"),
    }
}

/// A node that is off, and the guests it had.
fn last_known(ask: &Ask<'_>, node: &Node) -> Vec<Value> {
    let mut list = vec![offline(node)];
    for GuestId { kind, vmid } in ask.known(node) {
        let Some(id) = ids::to_api(node.api_prefix, vmid) else {
            continue;
        };
        if !ask.may(Privilege::VmAudit, Target::Guest(node.id, vmid)) {
            continue;
        }
        let kind = match kind {
            GuestKind::Vm => "qemu",
            GuestKind::Container => "lxc",
        };
        list.push(json!({
            "id": format!("{kind}/{id}"), "vmid": id, "node": node.name_in_api(),
            "type": kind, "status": "unknown",
        }));
    }
    list
}

fn offline(node: &Node) -> Value {
    let name = node.name_in_api();
    json!({ "id": format!("node/{name}"), "node": name, "type": "node", "status": "offline" })
}

/// Changes the names and the IDs in the fields where Proxmox puts them. A number stays
/// a number and a text stays a text.
fn translate(node: &Node, entry: &mut Value) {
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
    let new = upid.and_then(|upid| ids::upid_to_api(node, upid));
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
