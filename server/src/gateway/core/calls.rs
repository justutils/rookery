//! The calls of Proxmox that Rookery serves. No other call and no other parameter passes.

use axum::http::Method;

use super::super::Privilege;
use crate::pve::{GuestCommand, GuestKind, Many};
use Privilege::*;

pub struct Call {
    pub method: Method,
    /// As the documentation of Proxmox writes it.
    pub path: &'static str,
    pub need: Need,
    pub params: &'static [&'static str],
    pub(in crate::gateway) work: Work,
}

/// The privileges of a call. One of them is enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Every token may ask. What it cannot see is left out.
    Nothing,
    Everywhere(&'static [Privilege]),
    Node(&'static [Privilege]),
    Guest(&'static [Privilege]),
}

impl Need {
    pub fn privileges(self) -> &'static [Privilege] {
        match self {
            Need::Nothing => &[],
            Need::Everywhere(all) | Need::Node(all) | Need::Guest(all) => all,
        }
    }

    /// Where Proxmox looks for them.
    pub fn path(self) -> &'static str {
        match self {
            Need::Nothing | Need::Everywhere(_) => "/",
            Need::Node(_) => "/nodes/{node}",
            Need::Guest(_) => "/vms/{vmid}",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gateway) enum Work {
    Version,
    Nodes,
    Resources,
    AllTasks,
    ClusterStatus,
    Permissions,
    /// The answer of the node has no name and no ID.
    Pass,
    /// The answer has names and IDs in their usual fields.
    Translate,
    Guests,
    Storages,
    Tasks,
    Task,
    Power(GuestCommand),
    Many(Many),
    CreateSnapshot,
    RollBack,
    DeleteSnapshot,
    Config,
    NodeCommand,
}

const fn get(path: &'static str, need: Need, params: &'static [&'static str], work: Work) -> Call {
    Call {
        method: Method::GET,
        path,
        need,
        params,
        work,
    }
}

/// A call that changes something.
const fn change(
    method: Method,
    path: &'static str,
    need: Need,
    params: &'static [&'static str],
    work: Work,
) -> Call {
    Call {
        method,
        path,
        need,
        params,
        work,
    }
}

const fn power(path: &'static str, params: &'static [&'static str], command: GuestCommand) -> Call {
    change(Method::POST, path, POWER, params, Work::Power(command))
}

const fn many(path: &'static str, params: &'static [&'static str], what: Many) -> Call {
    change(Method::POST, path, Need::Nothing, params, Work::Many(what))
}

const POWER: Need = Need::Guest(&[VmPowerMgmt]);
const SNAPSHOT: Need = Need::Guest(&[VmSnapshot]);
const ROLL_BACK: Need = Need::Guest(&[VmSnapshot, VmSnapshotRollback]);
/// One of these opens the call. Then each option needs its own.
const CONFIG_CT: Need = Need::Guest(&[
    VmConfigDisk,
    VmConfigCpu,
    VmConfigMemory,
    VmConfigNetwork,
    VmConfigOptions,
]);
const CONFIG_VM: Need = Need::Guest(&[
    VmConfigDisk,
    VmConfigCdrom,
    VmConfigCpu,
    VmConfigMemory,
    VmConfigNetwork,
    VmConfigHWType,
    VmConfigOptions,
    VmConfigCloudinit,
]);
const OPTIONS_CT: &[&str] = &[
    "cores",
    "delete",
    "description",
    "digest",
    "hostname",
    "memory",
    "onboot",
    "revert",
    "swap",
    "tags",
];
const OPTIONS_VM: &[&str] = &[
    "cores",
    "delete",
    "description",
    "digest",
    "memory",
    "name",
    "onboot",
    "revert",
    "sockets",
    "tags",
];
const SEE_NODE: Need = Need::Node(&[SysAudit]);
const SEE_GUEST: Need = Need::Guest(&[VmAudit]);

pub const CALLS: &[Call] = &[
    get("/version", Need::Nothing, &[], Work::Version),
    get("/nodes", Need::Nothing, &[], Work::Nodes),
    get("/access/permissions", Need::Nothing, &[], Work::Permissions),
    get(
        "/cluster/resources",
        Need::Nothing,
        &["type"],
        Work::Resources,
    ),
    get(
        "/cluster/status",
        Need::Everywhere(&[SysAudit]),
        &[],
        Work::ClusterStatus,
    ),
    get("/nodes/{node}/status", SEE_NODE, &[], Work::Pass),
    // With the notes. To change them takes the password of root, so their PUT is not here.
    get("/nodes/{node}/config", SEE_NODE, &["property"], Work::Pass),
    get(
        "/nodes/{node}/rrddata",
        SEE_NODE,
        &["timeframe", "cf"],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/apt/update",
        Need::Node(&[SysAudit, SysModify]),
        &[],
        Work::Pass,
    ),
    get("/nodes/{node}/apt/versions", SEE_NODE, &[], Work::Pass),
    get(
        "/nodes/{node}/apt/history",
        SEE_NODE,
        &["limit", "package", "since", "until"],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/apt/transaction-changelogs",
        SEE_NODE,
        &["start-index", "start-time"],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/apt/installed-changelog",
        SEE_NODE,
        &["name", "since-version", "to-version"],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/apt/termlog",
        Need::Node(&[SysSyslog]),
        &["format", "start-index", "start-time"],
        Work::Pass,
    ),
    get("/nodes/{node}/apt/repositories", SEE_NODE, &[], Work::Pass),
    get(
        "/nodes/{node}/journal",
        Need::Node(&[SysSyslog]),
        &[
            "endcursor",
            "identifiers",
            "kernel",
            "lastentries",
            "priority",
            "service",
            "since",
            "startcursor",
            "structured",
            "unit",
            "units",
            "until",
        ],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/storage",
        Need::Nothing,
        &["content", "enabled", "format", "storage"],
        Work::Storages,
    ),
    get(
        "/nodes/{node}/tasks",
        Need::Nothing,
        &[
            "errors",
            "limit",
            "since",
            "source",
            "start",
            "statusfilter",
            "typefilter",
            "until",
            "userfilter",
            "vmid",
        ],
        Work::Tasks,
    ),
    get(
        "/nodes/{node}/tasks/{upid}/status",
        Need::Nothing,
        &[],
        Work::Task,
    ),
    get(
        "/nodes/{node}/tasks/{upid}/log",
        Need::Nothing,
        &["limit", "start"],
        Work::Task,
    ),
    get("/nodes/{node}/lxc", Need::Nothing, &[], Work::Guests),
    get("/nodes/{node}/qemu", Need::Nothing, &["full"], Work::Guests),
    get(
        "/nodes/{node}/lxc/{vmid}/status/current",
        SEE_GUEST,
        &[],
        Work::Translate,
    ),
    get(
        "/nodes/{node}/qemu/{vmid}/status/current",
        SEE_GUEST,
        &[],
        Work::Translate,
    ),
    get(
        "/nodes/{node}/lxc/{vmid}/config",
        SEE_GUEST,
        &["current", "snapshot"],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/qemu/{vmid}/config",
        SEE_GUEST,
        &["current", "snapshot"],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/lxc/{vmid}/pending",
        SEE_GUEST,
        &[],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/qemu/{vmid}/pending",
        SEE_GUEST,
        &[],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/lxc/{vmid}/rrddata",
        SEE_GUEST,
        &["timeframe", "cf"],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/qemu/{vmid}/rrddata",
        SEE_GUEST,
        &["timeframe", "cf"],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/lxc/{vmid}/snapshot",
        SEE_GUEST,
        &[],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/qemu/{vmid}/snapshot",
        SEE_GUEST,
        &[],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/lxc/{vmid}/feature",
        SEE_GUEST,
        &["feature", "snapname"],
        Work::Translate,
    ),
    get(
        "/nodes/{node}/qemu/{vmid}/feature",
        SEE_GUEST,
        &["feature", "snapname"],
        Work::Translate,
    ),
    get(
        "/nodes/{node}/lxc/{vmid}/interfaces",
        SEE_GUEST,
        &[],
        Work::Pass,
    ),
    get(
        "/nodes/{node}/qemu/{vmid}/agent/network-get-interfaces",
        Need::Guest(&[VmGuestAgentAudit, VmGuestAgentUnrestricted]),
        &[],
        Work::Pass,
    ),
    change(
        Method::POST,
        "/nodes/{node}/status",
        Need::Node(&[SysPowerMgmt]),
        &["command"],
        Work::NodeCommand,
    ),
    power(
        "/nodes/{node}/lxc/{vmid}/status/start",
        &["debug"],
        GuestCommand::Start,
    ),
    power(
        "/nodes/{node}/lxc/{vmid}/status/shutdown",
        &["forceStop", "timeout"],
        GuestCommand::Shutdown,
    ),
    power(
        "/nodes/{node}/lxc/{vmid}/status/stop",
        &["overrule-shutdown"],
        GuestCommand::Stop,
    ),
    power(
        "/nodes/{node}/lxc/{vmid}/status/reboot",
        &["timeout"],
        GuestCommand::Reboot,
    ),
    change(
        Method::POST,
        "/nodes/{node}/lxc/{vmid}/snapshot",
        SNAPSHOT,
        &["description", "snapname"],
        Work::CreateSnapshot,
    ),
    change(
        Method::DELETE,
        "/nodes/{node}/lxc/{vmid}/snapshot/{snapname}",
        SNAPSHOT,
        &["force"],
        Work::DeleteSnapshot,
    ),
    change(
        Method::POST,
        "/nodes/{node}/lxc/{vmid}/snapshot/{snapname}/rollback",
        ROLL_BACK,
        &["start"],
        Work::RollBack,
    ),
    change(
        Method::PUT,
        "/nodes/{node}/lxc/{vmid}/config",
        CONFIG_CT,
        OPTIONS_CT,
        Work::Config,
    ),
    power(
        "/nodes/{node}/qemu/{vmid}/status/start",
        &["timeout"],
        GuestCommand::Start,
    ),
    power(
        "/nodes/{node}/qemu/{vmid}/status/shutdown",
        &["forceStop", "timeout"],
        GuestCommand::Shutdown,
    ),
    power(
        "/nodes/{node}/qemu/{vmid}/status/stop",
        &["overrule-shutdown", "timeout"],
        GuestCommand::Stop,
    ),
    power(
        "/nodes/{node}/qemu/{vmid}/status/reboot",
        &["timeout"],
        GuestCommand::Reboot,
    ),
    power(
        "/nodes/{node}/qemu/{vmid}/status/reset",
        &[],
        GuestCommand::Reset,
    ),
    // With `todisk` it is a hibernation.
    power(
        "/nodes/{node}/qemu/{vmid}/status/suspend",
        &["todisk"],
        GuestCommand::Pause,
    ),
    power(
        "/nodes/{node}/qemu/{vmid}/status/resume",
        &[],
        GuestCommand::Resume,
    ),
    change(
        Method::POST,
        "/nodes/{node}/qemu/{vmid}/snapshot",
        SNAPSHOT,
        &["description", "snapname", "vmstate"],
        Work::CreateSnapshot,
    ),
    change(
        Method::DELETE,
        "/nodes/{node}/qemu/{vmid}/snapshot/{snapname}",
        SNAPSHOT,
        &["force"],
        Work::DeleteSnapshot,
    ),
    change(
        Method::POST,
        "/nodes/{node}/qemu/{vmid}/snapshot/{snapname}/rollback",
        ROLL_BACK,
        &["start", "sync-time-on-resume"],
        Work::RollBack,
    ),
    change(
        Method::PUT,
        "/nodes/{node}/qemu/{vmid}/config",
        CONFIG_VM,
        OPTIONS_VM,
        Work::Config,
    ),
    change(
        Method::POST,
        "/nodes/{node}/qemu/{vmid}/config",
        CONFIG_VM,
        OPTIONS_VM,
        Work::Config,
    ),
];

/// Calls that need one node where Proxmox VE speaks of its whole cluster. Its own format cannot
/// say which node, so it does not serve them. The list of all the tasks is here
/// because only PDM asks for it with filters.
pub const ONE_NODE: &[Call] = &[
    // What can be seen depends on each node.
    get("/cluster/tasks", Need::Nothing, &[], Work::AllTasks),
    get("/version", SEE_NODE, &[], Work::Pass),
    get("/cluster/status", SEE_NODE, &[], Work::Pass),
    // The first free ID. It says something about the guests.
    get("/cluster/nextid", Need::Node(&[VmAudit]), &[], Work::Pass),
    // Their need is for each guest in `vms`, so it is checked there.
    many(
        "/cluster/bulk-action/guest/start",
        &["max-workers", "timeout", "vms"],
        Many::Start,
    ),
    many(
        "/cluster/bulk-action/guest/shutdown",
        &["force-stop", "max-workers", "timeout", "vms"],
        Many::Shutdown,
    ),
    many(
        "/cluster/bulk-action/guest/suspend",
        &["max-workers", "vms"],
        Many::Hibernate,
    ),
];

/// The privilege for one option of a guest. Those without one are not served.
pub(super) fn option_privilege(kind: GuestKind, option: &str) -> Option<Privilege> {
    Some(match (kind, option) {
        (_, "cores") | (GuestKind::Vm, "sockets") => VmConfigCpu,
        (_, "memory") | (GuestKind::Container, "swap") => VmConfigMemory,
        (GuestKind::Container, "hostname") => VmConfigNetwork,
        (GuestKind::Vm, "name") | (_, "description" | "onboot" | "tags") => VmConfigOptions,
        _ => return None,
    })
}

/// What stands in the braces of an address: the name there, and the text that the client wrote.
pub type Places<'a> = Vec<(&'a str, String)>;

/// Reads an address. There is nothing if it is not of this form.
pub fn places<'a>(form: &'a str, parts: &[String]) -> Option<Places<'a>> {
    let wanted: Vec<_> = form[1..].split('/').collect();
    if wanted.len() != parts.len() {
        return None;
    }
    let mut found = Vec::new();
    for (wanted, part) in wanted.into_iter().zip(parts) {
        match wanted.strip_prefix('{') {
            Some(name) => found.push((name.trim_end_matches('}'), part.clone())),
            None if wanted == part => {}
            None => return None,
        }
    }
    Some(found)
}
