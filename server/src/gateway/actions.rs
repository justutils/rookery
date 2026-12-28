//! The calls that change something. Those on guests become jobs, as from the pages.

use axum::http::Method;
use serde_json::{Map as Object, Value, json};

use super::answer::Answer;
use super::calls::{self, Work};
use super::{Ask, NOT_IN_SCHEMA, Privilege, Target};
use crate::jobs::{self, Action, ApiRequest, JobError};
use crate::nodes::Node;
use crate::power::{self, PowerError};
use crate::pve::{GuestId, GuestKind, NodeCommand, PveError, guest_path};

impl Ask<'_> {
    /// Does what the call asks. Nothing is ever sent twice.
    pub(super) async fn act(&self, node: &Node) -> Result<Answer, Answer> {
        if self.call.work == Work::NodeCommand {
            return self.node_command(node).await;
        }
        let Some(guest) = self.guest else {
            return Err(Answer::error(500, "internal error\n"));
        };
        let snapshot = || self.snapshot.clone().unwrap_or_default();
        let (action, detail) = match self.call.work {
            Work::Config => {
                self.check_options(guest)?;
                let answer = self.translated(node, self.pass(node, &self.params).await?);
                // The name and the tags are in the lists too.
                let _ = self.state.poller.read_guests(node.id).await;
                return Ok(answer);
            }
            Work::Power(command) => (command.into(), String::new()),
            Work::CreateSnapshot => {
                let name = self.param("snapname").unwrap_or_default();
                (Action::SnapshotCreate, name.to_owned())
            }
            Work::DeleteSnapshot => (Action::SnapshotDelete, snapshot()),
            Work::RollBack => {
                self.check_roll_back(node, guest, &snapshot()).await?;
                (Action::SnapshotRollback, snapshot())
            }
            _ => return Err(Answer::error(500, "internal error\n")),
        };
        self.job(node, guest, action, &detail).await
    }

    async fn job(
        &self,
        node: &Node,
        guest: GuestId,
        action: Action,
        detail: &str,
    ) -> Result<Answer, Answer> {
        if self.is_off(node) {
            return Err(Answer::error(595, "No route to host"));
        }
        if let Err(error) = self.state.poller.read_guests(node.id).await {
            // Without the list nobody knows what this action would cross.
            tracing::warn!("server {}: cannot read its guests: {error}", node.id);
            return Err(Answer::error(595, "Connection timed out"));
        }
        let known = self.state.guests.get(node.id, guest.vmid);
        if !known.is_ok_and(|known| known.status.kind == guest.kind) {
            // The node knows better, and says so.
            let body = self.pass(node, &self.params).await?;
            return Ok(self.translated(node, body));
        }
        let request = ApiRequest {
            method: self.call.method.clone(),
            path: self.path.clone(),
            params: self.params.clone(),
        };
        let sent = jobs::pass(self.state, node.id, guest.vmid, action, detail, request).await;
        match sent {
            Ok(raw) => Ok(self.translated(node, self.read(node, raw)?)),
            Err(error) => Err(match error.downcast_ref() {
                Some(JobError::Busy(running)) => self.locked(node, guest, *running),
                _ => Answer::internal(&error),
            }),
        }
    }

    /// The answer of Proxmox while another action holds the guest.
    fn locked(&self, node: &Node, guest: GuestId, running: Action) -> Answer {
        let lock = match running {
            Action::SnapshotCreate => Some("snapshot"),
            Action::SnapshotRollback => Some("rollback"),
            Action::SnapshotDelete => Some("snapshot-delete"),
            Action::Create => Some("create"),
            Action::Clone => Some("clone"),
            Action::Delete => Some("destroyed"),
            Action::DiskAdd | Action::DiskGrow => None,
            Action::Start | Action::Shutdown | Action::Stop | Action::Reboot => None,
        };
        let id = super::ids::to_api(node.api_prefix, guest.vmid).unwrap_or_default();
        let (kind, file) = match guest.kind {
            GuestKind::Container => ("CT", format!("/run/lock/lxc/pve-config-{id}.lock")),
            GuestKind::Vm => ("VM", format!("/var/lock/qemu-server/lock-{id}.conf")),
        };
        let text = match lock {
            Some(lock) => format!("{kind} is locked ({lock})\n"),
            None => format!("can't lock file '{file}' - got timeout\n"),
        };
        Answer::error(500, &text)
    }

    /// Going back can turn a guest on or off. Proxmox asks for the privilege of that too.
    async fn check_roll_back(
        &self,
        node: &Node,
        guest: GuestId,
        snapshot: &str,
    ) -> Result<(), Answer> {
        let needed = Privilege::VmPowerMgmt;
        if self.may(needed, Target::Guest(node.id, guest.vmid)) {
            return Ok(());
        }
        let path = guest_path(&node.pve_node, guest);
        let current = format!("{path}/status/current");
        let current = self.send(node, &Method::GET, &current, &[]).await?;
        let running = current["data"]["status"] == "running";
        let mut starts = self
            .params
            .iter()
            .any(|(name, value)| name == "start" && value != "0");
        if guest.kind == GuestKind::Vm {
            // One with the RAM leaves the VM on.
            let list = format!("{path}/snapshot");
            let list = self.send(node, &Method::GET, &list, &[]).await?;
            let mut list = list["data"].as_array().into_iter().flatten();
            let found = list.find(|one| one["name"] == snapshot);
            let memory = found.map(|one| &one["vmstate"]);
            starts |= memory.is_some_and(|memory| super::number(memory).is_some_and(|n| n != 0));
        }
        if running == starts {
            return Ok(());
        }
        Err(self.missing(guest, needed))
    }

    /// Each option has its own privilege. The names in `delete` and `revert` are options too.
    fn check_options(&self, guest: GuestId) -> Result<(), Answer> {
        let mut wrong = Object::new();
        let mut needed = Vec::new();
        for (name, value) in &self.params {
            if name == "digest" {
                continue;
            }
            let list = name == "delete" || name == "revert";
            let options: Vec<_> = if list {
                let split = |c: char| c.is_whitespace() || matches!(c, ',' | ';' | '\0');
                value.split(split).filter(|one| !one.is_empty()).collect()
            } else {
                vec![name.as_str()]
            };
            for option in options {
                match calls::option_privilege(guest.kind, option) {
                    Some(privilege) => needed.push(privilege),
                    None => {
                        wrong.insert(name.clone(), json!(format!("unknown option '{option}'")));
                    }
                }
            }
        }
        if !wrong.is_empty() {
            return Err(Answer::wrong_all(wrong));
        }
        let node = self.node.as_ref().map(|node| node.id).unwrap_or_default();
        let target = Target::Guest(node, guest.vmid);
        match needed.into_iter().find(|one| !self.may(*one, target)) {
            Some(privilege) => Err(self.missing(guest, privilege)),
            None => Ok(()),
        }
    }

    fn missing(&self, guest: GuestId, privilege: Privilege) -> Answer {
        let prefix = self.node.as_ref().map(|node| node.api_prefix);
        let id = super::ids::to_api(prefix.unwrap_or_default(), guest.vmid);
        let path = format!("/vms/{}", id.unwrap_or_default());
        Answer::forbidden(&path, privilege.name())
    }

    async fn node_command(&self, node: &Node) -> Result<Answer, Answer> {
        let command = match self.param("command") {
            Some("shutdown") => NodeCommand::Shutdown,
            Some("reboot") => NodeCommand::Reboot,
            None => {
                let text = "property is missing and it is not optional";
                return Err(Answer::wrong("command", text));
            }
            Some(other) => {
                let text = format!(
                    "value '{other}' does not have a value in the enumeration 'reboot, shutdown'"
                );
                return Err(Answer::wrong("command", &text));
            }
        };
        let off = || Answer::error(595, "No route to host");
        if self.is_off(node) {
            return Err(off());
        }
        let acting = self.state.poller.act(node.id).await.ok_or_else(off)?;
        let Err(error) = power::stop(self.state, acting, command).await else {
            return Ok(Answer::data(Value::Null));
        };
        if let Some(PowerError::Busy) = error.downcast_ref() {
            return Err(Answer::error(500, "the node is already shutting down\n"));
        }
        Err(match error.downcast_ref() {
            Some(PveError::Api { status, message }) => Answer::error(*status, message),
            Some(PveError::Forbidden(message)) => Answer::error(403, message),
            Some(PveError::Unauthorized) => Answer::error(500, "authentication failure\n"),
            Some(PveError::Unreachable(_)) => Answer::error(596, "Connection reset by peer"),
            _ => Answer::internal(&error),
        })
    }

    /// An answer that is nothing or the ID of a task.
    fn translated(&self, node: &Node, mut body: Value) -> Answer {
        let upid = body["data"].as_str();
        if let Some(upid) = upid.and_then(|upid| self.map.upid_to_api(node, upid)) {
            body["data"] = json!(upid);
        }
        Answer::body(body)
    }

    fn param(&self, wanted: &str) -> Option<&str> {
        let mut params = self.params.iter();
        let found = params.find(|(name, _)| name == wanted);
        found.map(|(_, value)| value.as_str())
    }
}

/// The text for a parameter that the call does not have.
pub(super) fn not_served(errors: &mut Object<String, Value>, name: &str) {
    errors.insert(name.to_owned(), json!(NOT_IN_SCHEMA));
}
