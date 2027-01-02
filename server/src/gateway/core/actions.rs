//! The calls that change something. Those on guests become jobs, as from the pages.

use axum::http::Method;
use serde_json::{Map as Object, Value, json};

use super::calls::{self, Work};
use super::{Ask, Fault, Privilege, Target, Where, internal, read};
use crate::jobs::{self, Action, ApiRequest, Held, JobError, Others, Wanted};
use crate::nodes::Node;
use crate::power::{self, PowerError};
use crate::pve::{GuestCommand, GuestId, GuestKind, How, Many, NodeCommand, PveError, guest_path};

impl Ask<'_> {
    /// Does what the call asks. Nothing is ever sent twice.
    pub(super) async fn act(&self, node: &Node) -> Result<Value, Fault> {
        if self.call.work == Work::NodeCommand {
            return self.node_command(node).await;
        }
        if let Work::Many(what) = self.call.work {
            return self.many(node, what).await;
        }
        let Some(guest) = self.guest else {
            return Err(internal("this action is about a guest"));
        };
        let snapshot = || self.snapshot.clone().unwrap_or_default();
        let (action, detail) = match self.call.work {
            Work::Config => {
                self.check_options(guest)?;
                let answer = self.pass(node, &self.params).await?;
                // The name and the tags are in the lists too.
                let _ = self.state.poller.read_guests(node.id).await;
                return Ok(answer);
            }
            Work::Power(GuestCommand::Pause) if self.is_on("todisk") => {
                self.check_hibernation(node, guest)?;
                (Action::Hibernate, String::new())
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
            _ => return Err(internal("this call changes nothing")),
        };
        self.job(node, guest, action, &detail).await
    }

    async fn job(
        &self,
        node: &Node,
        guest: GuestId,
        action: Action,
        detail: &str,
    ) -> Result<Value, Fault> {
        if self.is_off(node) {
            return Err(Fault::Off);
        }
        if let Err(error) = self.state.poller.read_guests(node.id).await {
            // Without the list nobody knows what this action would cross.
            tracing::warn!("server {}: cannot read its guests: {error}", node.id);
            return Err(Fault::lost(595, "Connection timed out"));
        }
        let known = self.state.guests.get(node.id, guest.vmid);
        if !known.is_ok_and(|known| known.status.kind == guest.kind) {
            // The node knows better, and says so.
            return self.pass(node, &self.params).await;
        }
        let request = ApiRequest {
            method: self.call.method.clone(),
            path: self.path.clone(),
            params: self.params.clone(),
        };
        let sent = jobs::pass(self.state, node.id, guest.vmid, action, detail, request).await;
        match sent {
            Ok(raw) => read(raw),
            Err(error) => Err(match error.downcast_ref() {
                Some(JobError::Busy(running)) => Fault::Locked {
                    guest,
                    running: *running,
                },
                _ => error.into(),
            }),
        }
    }

    /// The RAM of a VM goes to a storage. Proxmox asks for the privileges of a new disk too.
    fn check_hibernation(&self, node: &Node, guest: GuestId) -> Result<(), Fault> {
        let target = Target::Guest(node.id, guest.vmid);
        let needed = [Privilege::VmConfigDisk, Privilege::DatastoreAllocateSpace];
        match needed.into_iter().find(|one| !self.may(*one, target)) {
            Some(privilege) => Err(missing(privilege)),
            None => Ok(()),
        }
    }

    /// Going back can turn a guest on or off. Proxmox asks for the privilege of that too.
    async fn check_roll_back(
        &self,
        node: &Node,
        guest: GuestId,
        snapshot: &str,
    ) -> Result<(), Fault> {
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
        Err(missing(needed))
    }

    /// Each option has its own privilege. The names in `delete` and `revert` are options too.
    fn check_options(&self, guest: GuestId) -> Result<(), Fault> {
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
            return Err(Fault::Wrong(wrong));
        }
        let node = self.node.as_ref().map(|node| node.id).unwrap_or_default();
        let target = Target::Guest(node, guest.vmid);
        match needed.into_iter().find(|one| !self.may(*one, target)) {
            Some(privilege) => Err(missing(privilege)),
            None => Ok(()),
        }
    }

    async fn node_command(&self, node: &Node) -> Result<Value, Fault> {
        let command = match self.param("command") {
            Some("shutdown") => NodeCommand::Shutdown,
            Some("reboot") => NodeCommand::Reboot,
            None => {
                let text = "property is missing and it is not optional";
                return Err(Fault::wrong("command", text));
            }
            Some(other) => {
                let text = format!(
                    "value '{other}' does not have a value in the enumeration 'reboot, shutdown'"
                );
                return Err(Fault::wrong("command", &text));
            }
        };
        if self.is_off(node) {
            return Err(Fault::Off);
        }
        let acting = self.state.poller.act(node.id).await.ok_or(Fault::Off)?;
        let Err(error) = power::stop(self.state, acting, command).await else {
            return Ok(json!({ "data": null }));
        };
        match error.downcast_ref() {
            Some(PowerError::Busy) => return Err(Fault::Busy),
            Some(PowerError::Updating) => return Err(Fault::Updating),
            Some(PowerError::GuestUpdating) => return Err(Fault::GuestUpdating),
            _ => {}
        }
        Err(of_node(error))
    }

    /// One task for the guests in `vms`. Each of them needs the permission.
    async fn many(&self, node: &Node, what: Many) -> Result<Value, Fault> {
        let mut vmids = Vec::new();
        for (_, text) in self.params.iter().filter(|(name, _)| name == "vms") {
            let vmid = text.parse().ok().filter(|vmid: &u32| *vmid >= 100);
            vmids.push(vmid.ok_or_else(|| Fault::wrong("vms", "value does not look like a VMID"))?);
        }
        // For Proxmox an empty list is every guest, and here nobody said that.
        if vmids.is_empty() {
            return Err(Fault::wrong(
                "vms",
                "property is missing and it is not optional",
            ));
        }
        let number = |name| match self.param(name) {
            None => Ok(None),
            Some(text) => text
                .parse::<u32>()
                .map(Some)
                .map_err(|_| Fault::wrong(name, "type check ('integer') failed")),
        };
        let how = How {
            force_stop: self.param("force-stop").map(|_| self.is_on("force-stop")),
            timeout: number("timeout")?,
            max_workers: number("max-workers")?,
        };
        let needed = match what {
            Many::Start | Many::Shutdown => &[Privilege::VmPowerMgmt][..],
            Many::Hibernate => &[
                Privilege::VmPowerMgmt,
                Privilege::VmConfigDisk,
                Privilege::DatastoreAllocateSpace,
            ],
        };
        let check = |vmid: u32| {
            let target = Target::Guest(node.id, vmid);
            let missed = needed.iter().find(|one| !self.may(**one, target));
            missed.map_or(Ok(()), |one| Err(missing(*one)))
        };
        // First what is known here, so that nobody learns which guests there are.
        vmids.iter().try_for_each(|vmid| check(*vmid))?;
        if self.is_off(node) {
            return Err(Fault::Off);
        }
        if let Err(error) = self.state.poller.read_guests(node.id).await {
            tracing::warn!("server {}: cannot read its guests: {error}", node.id);
            return Err(Fault::lost(595, "Connection timed out"));
        }
        for vmid in &vmids {
            let guest = self.state.guests.get(node.id, *vmid);
            let guest = guest.map_err(|_| Fault::NoGuest)?;
            self.confirm(node, guest.status.id()).await?;
            check(*vmid)?;
        }
        let wanted = vmids.into_iter().map(|vmid| Wanted {
            vmid,
            identity: None,
        });
        let wanted = wanted.collect();
        let sent = jobs::many(self.state, node.id, what, wanted, how, Others::Send).await;
        match sent {
            Ok(accepted) => match accepted.upid {
                Some(upid) => Ok(json!({ "data": upid })),
                None => Err(Fault::lost(596, "Connection reset by peer")),
            },
            Err(error) => Err(match error.downcast_ref() {
                Some(Held { guest, running }) => Fault::Locked {
                    guest: *guest,
                    running: *running,
                },
                None => match error.downcast_ref() {
                    Some(JobError::NodeOff) => Fault::Off,
                    Some(JobError::NoBulkActions | JobError::Lacks(_)) => {
                        Fault::node(501, &error.to_string())
                    }
                    _ => of_node(error),
                },
            }),
        }
    }

    /// Whether Proxmox reads it as a yes, or does not know it and says so.
    fn is_on(&self, wanted: &str) -> bool {
        let value = self.param(wanted).map(str::to_ascii_lowercase);
        value.is_some_and(|value| !matches!(value.as_str(), "0" | "off" | "no" | "false"))
    }

    fn param(&self, wanted: &str) -> Option<&str> {
        let mut params = self.params.iter();
        let found = params.find(|(name, _)| name == wanted);
        found.map(|(_, value)| value.as_str())
    }
}

fn of_node(error: anyhow::Error) -> Fault {
    match error.downcast_ref() {
        Some(PveError::Api { status, message }) => Fault::node(*status, message),
        Some(PveError::Forbidden(message)) => Fault::node(403, message),
        Some(PveError::Unauthorized) => Fault::NodeToken,
        Some(PveError::Unreachable(_)) => Fault::lost(596, "Connection reset by peer"),
        _ => error.into(),
    }
}

fn missing(privilege: Privilege) -> Fault {
    Fault::Forbidden {
        place: Where::Guest,
        privileges: vec![privilege],
    }
}
