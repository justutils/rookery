//! The calls about all the nodes. Each node is asked alone, and the formats put them together.

use std::collections::HashSet;

use axum::http::Method;
use futures_util::future::join_all;
use serde_json::Value;

use super::calls::Work;
use super::{Ask, Privilege, Target, number};
use crate::nodes::Node;
use crate::pve::GuestId;
use crate::tasks::{self, PATIENCE, TaskFilter};

/// What a node uses, which only `Sys.Audit` shows.
const STATISTICS: &[&str] = &[
    "uptime", "cpu", "mem", "disk", "maxcpu", "maxmem", "maxdisk",
];

/// With the name of the token, which the lists of Proxmox VE keep apart.
pub fn user_of(upid: &str) -> &str {
    upid.split(':').nth(7).unwrap_or_default()
}

impl Ask<'_> {
    /// What the token may see of each node. There is nothing for those that do not answer.
    pub async fn each<'n>(
        &self,
        nodes: impl IntoIterator<Item = &'n Node>,
    ) -> Vec<(&'n Node, Option<Vec<Value>>)> {
        let asked = nodes.into_iter().map(|node| async move {
            let answer = self.send(node, &Method::GET, self.call.path, &[]);
            let answer = tokio::time::timeout(PATIENCE, answer).await;
            let data = answer.ok().and_then(Result::ok);
            let data = data.and_then(|mut body| self.seen(node, body["data"].take()));
            (node, data)
        });
        join_all(asked).await
    }

    /// The tasks of a node that the token may see, from the newest. At least `wanted`, if the
    /// node has them. There is nothing for a node that does not answer.
    pub async fn tasks_of(
        &self,
        node: &Node,
        filter: &TaskFilter,
        wanted: usize,
    ) -> Option<Vec<Value>> {
        let mut own = None;
        if !self.may(Privilege::SysAudit, Target::Node(node.id)) {
            own = Some(self.own_tasks(node).await.ok()?);
        }
        let nothing = own.as_ref().is_some_and(HashSet::is_empty);
        // The node counts the tasks of everyone.
        let most = own.as_ref().map_or(wanted, |_| tasks::MOST);
        let query = filter.query(most).filter(|_| !nothing);
        let Some(query) = query else {
            return Some(Vec::new());
        };
        let path = format!("/nodes/{}/tasks", node.pve_node);
        let answer = self.send(node, &Method::GET, &path, &query);
        let answer = tokio::time::timeout(PATIENCE, answer).await;
        let Value::Array(mut list) = answer.ok()?.ok()?["data"].take() else {
            return None;
        };
        list.retain(|task| {
            let upid = task["upid"].as_str().unwrap_or_default();
            let kind = task["type"].as_str().unwrap_or_default();
            filter.keeps(task["endtime"].is_null(), kind, user_of(upid))
                && own.as_ref().is_none_or(|own| own.contains(upid))
        });
        list.truncate(wanted);
        Some(list)
    }

    fn seen(&self, node: &Node, data: Value) -> Option<Vec<Value>> {
        let entries = match data {
            Value::Array(entries) => entries,
            data if self.call.work == Work::Version => return Some(vec![data]),
            _ => return None,
        };
        if self.call.work == Work::Nodes {
            let mut own = entries
                .into_iter()
                .filter(|one| one["node"] == node.pve_node);
            return Some(vec![self.node_entry(node, own.next()?)]);
        }
        let entries = entries.into_iter();
        Some(
            entries
                .filter_map(|entry| self.resource(node, entry))
                .collect(),
        )
    }

    fn node_entry(&self, node: &Node, mut entry: Value) -> Value {
        if !self.may(Privilege::SysAudit, Target::Node(node.id))
            && let Some(entry) = entry.as_object_mut()
        {
            for name in STATISTICS {
                entry.remove(*name);
            }
        }
        entry
    }

    fn resource(&self, node: &Node, entry: Value) -> Option<Value> {
        let seen = match entry["type"].as_str()? {
            "node" => return Some(self.node_entry(node, entry)),
            "lxc" | "qemu" => {
                let vmid = number(&entry["vmid"])?;
                self.may(Privilege::VmAudit, Target::Guest(node.id, vmid))
            }
            "storage" => self.may(Privilege::DatastoreAudit, Target::Node(node.id)),
            _ => false,
        };
        seen.then_some(entry)
    }

    /// The guests that a node had when it last answered.
    pub fn known(&self, node: &Node) -> Vec<GuestId> {
        let guests = self.state.guests.of_node(node.id);
        let guests = guests.into_iter().flat_map(|known| known.guests);
        let id = |guest: crate::guests::GuestView| GuestId {
            kind: guest.status.kind,
            vmid: guest.status.vmid,
        };
        guests.map(id).collect()
    }

    /// The privileges of the token in a place.
    pub fn held(&self, target: Target) -> Vec<Privilege> {
        let all = Privilege::ALL.into_iter();
        all.filter(|one| self.may(*one, target)).collect()
    }
}
