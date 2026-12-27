//! The calls that put all the nodes together.

use std::net::IpAddr;
use std::time::Duration;

use axum::http::Method;
use futures_util::future::join_all;
use serde_json::{Map as Object, Value, json};

use super::answer::Answer;
use super::calls::Work;
use super::{Ask, Privilege, Target, ids, number};
use crate::nodes::Node;
use crate::pve::GuestKind;

/// A node that is slower than this counts as off, so the others are not held up.
const PATIENCE: Duration = Duration::from_secs(5);
/// What a node uses, which only `Sys.Audit` shows.
const STATISTICS: &[&str] = &[
    "uptime", "cpu", "mem", "disk", "maxcpu", "maxmem", "maxdisk",
];

impl Ask<'_> {
    pub(super) async fn of_cluster(&self) -> Result<Answer, Answer> {
        match self.call.work {
            Work::Version => self.version().await,
            Work::Nodes => self.nodes().await,
            Work::Resources => self.resources().await,
            Work::ClusterStatus => Ok(self.status()),
            _ => Ok(self.permissions()),
        }
    }

    /// What each node answers. There is nothing for those that do not.
    async fn ask_all(&self, path: &str) -> Vec<(&Node, Option<Value>)> {
        let asked = self.map.served().map(|node| async move {
            let answer = self.send(node, &Method::GET, path, &[]);
            let answer = tokio::time::timeout(PATIENCE, answer).await;
            let data = answer.ok().and_then(Result::ok);
            (node, data.map(|mut body| body["data"].take()))
        });
        join_all(asked).await
    }

    /// The oldest version, so that nobody expects more than every node has.
    async fn version(&self) -> Result<Answer, Answer> {
        let answers = self.ask_all("/version").await;
        let versions = answers.into_iter().filter_map(|(_, data)| data);
        let oldest = versions.min_by_key(|data| {
            let text = data["version"].as_str().unwrap_or_default();
            let numbers = text
                .split(['.', '-', '~'])
                .map_while(|one| one.parse().ok());
            numbers.collect::<Vec<u32>>()
        });
        let oldest = oldest.ok_or_else(|| Answer::error(595, "No route to host"))?;
        Ok(Answer::data(oldest))
    }

    async fn nodes(&self) -> Result<Answer, Answer> {
        let mut list = Vec::new();
        for (node, data) in self.ask_all("/nodes").await {
            let own = |entry: &Value| entry["node"] == node.pve_node;
            let entries = data.as_ref().and_then(Value::as_array);
            let found = entries.and_then(|entries| entries.iter().find(|entry| own(entry)));
            list.push(match found {
                Some(entry) => self.node_entry(node, entry.clone()),
                None => {
                    let mut entry = offline(node);
                    entry["ssl_fingerprint"] = json!(node.fingerprint);
                    entry
                }
            });
        }
        Ok(Answer::data(json!(list)))
    }

    fn node_entry(&self, node: &Node, mut entry: Value) -> Value {
        self.translate(node, &mut entry);
        if !self.may(Privilege::SysAudit, Target::Node(node.id))
            && let Some(entry) = entry.as_object_mut()
        {
            for name in STATISTICS {
                entry.remove(*name);
            }
        }
        entry
    }

    async fn resources(&self) -> Result<Answer, Answer> {
        let wanted = self.params.first().map(|(_, value)| value.as_str());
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
                return Err(Answer::wrong("type", &text));
            }
        };
        let mut list = Vec::new();
        for (node, data) in self.ask_all("/cluster/resources").await {
            match data {
                Some(Value::Array(entries)) => {
                    list.extend(
                        entries
                            .into_iter()
                            .filter_map(|entry| self.resource(node, entry)),
                    );
                }
                _ => list.extend(self.last_known(node)),
            }
        }
        list.retain(|entry| kinds.iter().any(|kind| entry["type"] == *kind));
        Ok(Answer::data(json!(list)))
    }

    fn resource(&self, node: &Node, mut entry: Value) -> Option<Value> {
        let seen = match entry["type"].as_str()? {
            "node" => return Some(self.node_entry(node, entry)),
            "lxc" | "qemu" => {
                let vmid = number(&entry["vmid"])?;
                ids::to_api(node.api_prefix, vmid)?;
                self.may(Privilege::VmAudit, Target::Guest(node.id, vmid))
            }
            "storage" => self.may(Privilege::DatastoreAudit, Target::Node(node.id)),
            _ => false,
        };
        self.translate(node, &mut entry);
        seen.then_some(entry)
    }

    /// A node that is off, and the guests it had.
    fn last_known(&self, node: &Node) -> Vec<Value> {
        let mut list = vec![offline(node)];
        let guests = self.state.guests.of_node(node.id);
        for guest in guests.into_iter().flat_map(|known| known.guests) {
            let vmid = guest.status.vmid;
            let Some(id) = ids::to_api(node.api_prefix, vmid) else {
                continue;
            };
            if !self.may(Privilege::VmAudit, Target::Guest(node.id, vmid)) {
                continue;
            }
            let kind = match guest.status.kind {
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

    fn status(&self) -> Answer {
        let nodes: Vec<_> = self.map.served().collect();
        // Proxmox marks the node that answers. The first one that is on stands for it.
        let local = nodes.iter().position(|node| !self.is_off(node));
        let mut list = vec![json!({
            "type": "cluster", "id": "cluster", "name": "rookery", "nodes": nodes.len(),
            "version": 1, "quorate": 1,
        })];
        for (place, node) in nodes.iter().enumerate() {
            let name = node.name_in_api();
            let mut entry = json!({
                "type": "node", "id": format!("node/{name}"), "name": name,
                "nodeid": node.api_prefix, "local": u8::from(local == Some(place)),
                "online": u8::from(!self.is_off(node)), "level": "",
            });
            if node.host.parse::<IpAddr>().is_ok() {
                entry["ip"] = json!(node.host);
            }
            list.push(entry);
        }
        Answer::data(json!(list))
    }

    /// The permissions of the token itself, on every place where it has some.
    fn permissions(&self) -> Answer {
        let mut places = vec![
            ("/".to_owned(), Target::Everything),
            ("/nodes".to_owned(), Target::Everything),
            ("/storage".to_owned(), Target::Everything),
            ("/vms".to_owned(), Target::Everything),
        ];
        for node in self.map.served() {
            let path = format!("/nodes/{}", node.name_in_api());
            places.push((path, Target::Node(node.id)));
            let guests = self.state.guests.of_node(node.id);
            for guest in guests.into_iter().flat_map(|known| known.guests) {
                let vmid = guest.status.vmid;
                if let Some(id) = ids::to_api(node.api_prefix, vmid) {
                    places.push((format!("/vms/{id}"), Target::Guest(node.id, vmid)));
                }
            }
        }
        let mut answer = Object::new();
        for (path, target) in places {
            let held = Privilege::ALL.into_iter();
            let held = held.filter(|privilege| self.may(*privilege, target));
            let held: Object<_, _> = held.map(|one| (one.name().to_owned(), json!(1))).collect();
            if !held.is_empty() {
                answer.insert(path, Value::Object(held));
            }
        }
        Answer::data(Value::Object(answer))
    }
}

fn offline(node: &Node) -> Value {
    let name = node.name_in_api();
    json!({ "id": format!("node/{name}"), "node": name, "type": "node", "status": "offline" })
}
