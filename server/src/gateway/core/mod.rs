//! What the calls do, whatever the format of the client. Here every name and every ID is the
//! real one of the node, and what goes wrong is a `Fault`.

mod actions;
pub(super) mod calls;
mod cluster;
mod fault;
mod top;

pub use cluster::user_of;
pub use fault::{Fault, Where};
pub use top::Point;

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::anyhow;
use axum::http::Method;
use serde_json::{Map as Object, Value, json};

use super::{Params, Privilege, Target, Token};
use crate::AppState;
use crate::nodes::Node;
use crate::pve::{
    GuestId, GuestKind, PveClient, Raw, RawError, guest_path, into_config, is_snapshot_name,
};
use crate::state::View;
use crate::tasks;
use crate::updates::NodeUpdates;
use calls::{Call, Need, Work};

const NOT_IN_SCHEMA: &str =
    "property is not defined in schema and the schema does not allow additional properties";

/// What a client asks, once its format has been read.
#[derive(Debug, Default)]
pub struct Asked {
    /// Nothing for a name that does not exist. The same for the ID and for the task.
    pub node: Option<Node>,
    pub vmid: Option<u32>,
    pub upid: Option<String>,
    pub snapshot: Option<String>,
    pub params: Params,
    /// What the format itself found wrong.
    pub wrong: Object<String, Value>,
}

/// A request that has passed the checks of its token and its address.
pub struct Ask<'a> {
    state: &'a AppState,
    token: Token,
    call: &'static Call,
    /// For the calls of one node.
    node: Option<Node>,
    guest: Option<GuestId>,
    /// The address on the node.
    path: String,
    upid: Option<String>,
    snapshot: Option<String>,
    params: Params,
}

impl<'a> Ask<'a> {
    /// Checks the permission for what the client names, and then the rest.
    pub fn new(
        state: &'a AppState,
        token: Token,
        call: &'static Call,
        asked: Asked,
    ) -> Result<Ask<'a>, Fault> {
        let Asked {
            node,
            vmid,
            upid,
            snapshot,
            params,
            wrong: mut errors,
        } = asked;
        let kind = if call.path.contains("/lxc/") {
            GuestKind::Container
        } else {
            GuestKind::Vm
        };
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
            return Err(refused(call));
        }

        let of_node = matches!(call.need, Need::Node(_) | Need::Guest(_));
        if (of_node || call.path.contains("{node}")) && node.is_none() {
            return Err(Fault::NoNode);
        }
        for (name, _) in &params {
            if !call.params.contains(&name.as_str()) {
                errors.insert(name.to_owned(), json!(NOT_IN_SCHEMA));
            }
        }
        if snapshot
            .as_ref()
            .is_some_and(|name| !is_snapshot_name(name))
        {
            errors.insert(
                "snapname".into(),
                json!("invalid format - invalid configuration ID"),
            );
        }
        let mut path = String::new();
        if let Some(node) = &node {
            let task = upid.as_ref();
            let task = task.and_then(|upid| crate::pve::task_path(upid).ok());
            if call.path.contains("{upid}") && task.is_none() {
                errors
                    .entry("upid")
                    .or_insert_with(|| json!("no such task"));
            }
            for part in call.path[1..].split('/') {
                path.push('/');
                path.push_str(&match part {
                    "{node}" => node.pve_node.clone(),
                    "{vmid}" => vmid.unwrap_or_default().to_string(),
                    "{upid}" => task.clone().unwrap_or_default(),
                    "{snapname}" => snapshot.clone().unwrap_or_default(),
                    part => part.to_owned(),
                });
            }
        }
        if !errors.is_empty() {
            return Err(Fault::Wrong(errors));
        }
        if call.path.contains("{vmid}") && guest.is_none() {
            return Err(Fault::NoGuest);
        }
        Ok(Ask {
            state,
            token,
            call,
            node,
            guest,
            path,
            upid,
            snapshot,
            params,
        })
    }

    pub fn may(&self, privilege: Privilege, target: Target) -> bool {
        self.token.may(privilege, target, &self.state.guests)
    }

    /// Whether the token has a permission for the node, or for something in it. Without a node,
    /// whether it has one for all of them.
    pub fn reaches(&self, node: Option<&Node>) -> bool {
        let id = node.map(|node| node.id);
        self.token.reaches(id, &self.state.guests)
    }

    /// What Rookery last read of the updates of a node.
    pub fn updates(&self, node: &Node) -> Option<Arc<NodeUpdates>> {
        self.state.poller.updates_of(node.id)
    }

    /// Asks the node who has the ID now, when a permission is for that guest alone. Another
    /// guest can have taken it since the last list.
    pub(super) async fn confirm(&self, node: &Node, guest: GuestId) -> Result<(), Fault> {
        if !self.token.names(node.id, guest.vmid) {
            return Ok(());
        }
        let path = format!("{}/config", guest_path(&node.pve_node, guest));
        let current = [("current".to_owned(), "1".to_owned())];
        let mut body = self.send(node, &Method::GET, &path, &current).await?;
        let options = serde_json::from_value(body["data"].take());
        let options = options.map_err(|_| internal("the configuration of a guest is no object"))?;
        let config = into_config(options);
        self.state.guests.confirm(node.id, guest, &config);
        let needed = self.call.need.privileges();
        let target = Target::Guest(node.id, guest.vmid);
        if needed.is_empty() || needed.iter().any(|one| self.may(*one, target)) {
            return Ok(());
        }
        Err(refused(self.call))
    }

    /// Does a call of one node. Returns the whole body of a good answer.
    pub async fn one(&self) -> Result<Value, Fault> {
        let node = self.node.as_ref().ok_or(Fault::NoNode)?;
        if let Some(guest) = self.guest {
            self.confirm(node, guest).await?;
        }
        let here = Target::Node(node.id);
        match self.call.work {
            Work::Pass | Work::Translate => self.pass(node, &self.params).await,
            Work::Storages if !self.may(Privilege::DatastoreAudit, here) => {
                Ok(json!({ "data": [] }))
            }
            Work::Storages => self.pass(node, &self.params).await,
            Work::Guests => {
                let mut body = self.pass(node, &self.params).await?;
                keep(&mut body, |entry| {
                    let vmid = number(&entry["vmid"]);
                    vmid.is_some_and(|vmid| {
                        self.may(Privilege::VmAudit, Target::Guest(node.id, vmid))
                    })
                });
                Ok(body)
            }
            Work::Tasks => self.tasks(node).await,
            Work::Task => {
                let own = async || {
                    let own = self.own_tasks(node).await?;
                    Ok::<_, Fault>(self.upid.as_ref().is_some_and(|upid| own.contains(upid)))
                };
                if !self.may(Privilege::SysAudit, here) && !own().await? {
                    return Err(Fault::Forbidden {
                        place: Where::Node,
                        privileges: vec![Privilege::SysAudit],
                    });
                }
                self.pass(node, &self.params).await
            }
            Work::Power(_)
            | Work::Many(_)
            | Work::CreateSnapshot
            | Work::RollBack
            | Work::DeleteSnapshot
            | Work::Config
            | Work::NodeCommand => self.act(node).await,
            Work::Version
            | Work::Nodes
            | Work::Resources
            | Work::AllTasks
            | Work::ClusterStatus
            | Work::Permissions => Err(internal("this call is about all the nodes")),
        }
    }

    /// The tasks that this token started.
    async fn own_tasks(&self, node: &Node) -> Result<HashSet<String>, Fault> {
        Ok(self.state.record.tasks(self.token.id, node.id).await?)
    }

    async fn tasks(&self, node: &Node) -> Result<Value, Fault> {
        let mut params = self.params.clone();
        let all = self.may(Privilege::SysAudit, Target::Node(node.id));
        if all {
            return self.pass(node, &params).await;
        }
        let own = self.own_tasks(node).await?;
        if own.is_empty() {
            return Ok(json!({ "data": [], "total": 0 }));
        }
        // The node counts the tasks of everyone, so the choice of the page is made here.
        let page = |name: &str, usual: usize| {
            let found = self.params.iter().find(|(one, _)| one == name);
            found.map_or(Some(usual), |(_, value)| value.parse().ok())
        };
        let page = page("start", 0).zip(page("limit", 50));
        if page.is_some() {
            params.retain(|(name, _)| name != "start" && name != "limit");
            params.push(("limit".into(), tasks::MOST.to_string()));
        }
        let mut body = self.pass(node, &params).await?;
        keep(&mut body, |entry| {
            own.contains(entry["upid"].as_str().unwrap_or_default())
        });
        if let Some(((start, limit), list)) = page.zip(body["data"].as_array_mut()) {
            let total = list.len();
            *list = list.drain(..).skip(start).take(limit).collect();
            body["total"] = json!(total);
        }
        Ok(body)
    }

    /// Sends the call to its node. Returns the whole body of a good answer.
    async fn pass(&self, node: &Node, params: &[(String, String)]) -> Result<Value, Fault> {
        self.send(node, &self.call.method, &self.path, params).await
    }

    async fn send(
        &self,
        node: &Node,
        method: &Method,
        path: &str,
        params: &[(String, String)],
    ) -> Result<Value, Fault> {
        if self.is_off(node) {
            return Err(Fault::Off);
        }
        let client = self.client(node).await?;
        read(client.raw(method.clone(), path, params).await)
    }

    async fn client(&self, node: &Node) -> Result<PveClient, Fault> {
        Ok(self.state.nodes.client(node.id).await?)
    }

    /// Whether Rookery already knows that the node does not answer.
    pub fn is_off(&self, node: &Node) -> bool {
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
}

/// The body of a good answer, or what went wrong.
fn read(raw: Result<Raw, RawError>) -> Result<Value, Fault> {
    let raw = raw.map_err(|RawError { status, message }| Fault::Lost { status, message })?;
    match raw.status {
        200 => Ok(raw.body),
        401 => Err(Fault::NodeToken),
        status => Err(Fault::Node {
            status,
            message: raw.body["message"]
                .as_str()
                .unwrap_or(&raw.reason)
                .to_owned(),
            errors: raw.body["errors"].as_object().cloned(),
        }),
    }
}

fn refused(call: &Call) -> Fault {
    Fault::Forbidden {
        place: match call.need {
            Need::Guest(_) => Where::Guest,
            Need::Node(_) => Where::Node,
            _ => Where::Everywhere,
        },
        privileges: call.need.privileges().to_vec(),
    }
}

fn internal(text: &'static str) -> Fault {
    Fault::Internal(anyhow!(text))
}

/// Keeps some entries of a list, and corrects their number.
pub fn keep(body: &mut Value, wanted: impl Fn(&Value) -> bool) {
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

/// Proxmox writes some numbers as text.
pub fn number(value: &Value) -> Option<u32> {
    match value {
        Value::String(text) => text.parse().ok(),
        value => value.as_u64()?.try_into().ok(),
    }
}
