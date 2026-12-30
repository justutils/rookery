//! The calls about all the nodes. Each node is asked alone, and the formats put them together.

use std::time::Duration;

use axum::http::Method;
use futures_util::future::join_all;
use serde_json::Value;

use super::calls::Work;
use super::{Ask, Privilege, Target, number};
use crate::nodes::Node;
use crate::pve::GuestId;

/// A node that is slower than this counts as off, so the others are not held up.
const PATIENCE: Duration = Duration::from_secs(5);
/// What a node uses, which only `Sys.Audit` shows.
const STATISTICS: &[&str] = &[
    "uptime", "cpu", "mem", "disk", "maxcpu", "maxmem", "maxdisk",
];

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
