//! The part of the Proxmox VE API that Rookery uses.

mod client;
mod console;
mod fingerprint;
mod journal;
mod packages;
mod types;

pub(crate) use client::guest_path;
pub(crate) use client::task_path;
pub use client::{
    GuestCommand, How, Many, NOT_CONNECTED, NodeCommand, PveClient, Raw, RawError,
    is_snapshot_name, is_storage_name,
};
pub use console::{Console, FRAME, NodeSocket, Screen};
pub use fingerprint::read_fingerprint;
pub use journal::{LogPage, LogQuery};
pub use packages::{ChangeEntry, Changed, Changes, HISTORY, Output, Transaction, shorten};
pub(crate) use types::into_config;
pub use types::{
    Bridge, Factors, Guest, GuestConfig, GuestId, GuestKind, GuestStatus, Holds, Interface, Level,
    LogEntry, Login, NodeNotes, NodeStatus, Official, Outcome, Package, Permissions, Range, Sample,
    Snapshot, Storage, Task, TaskState, Version, Volume,
};

/// The first version whose journal has levels.
pub const LOG_LEVELS: &[u32] = &[9, 2, 4];

/// The first version that acts on many guests in the way that PDM needs.
pub const BULK_ACTIONS: &[u32] = &[9, 0, 13];

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Missing {
    pub path: String,
    pub privilege: &'static str,
}

/// What the token lacks. Rookery works without these, with less to show.
pub fn missing_privileges(permissions: &Permissions, pve_node: &str) -> Vec<Missing> {
    let node = format!("/nodes/{pve_node}");
    [
        (node.as_str(), "Sys.PowerMgmt"),
        (node.as_str(), "Sys.Syslog"),
        ("/vms", "VM.Audit"),
        ("/storage", "Datastore.Audit"),
        ("/vms", "VM.PowerMgmt"),
        ("/vms", "VM.Console"),
        ("/vms", "VM.Snapshot"),
        ("/vms", "VM.GuestAgent.Audit"),
        ("/vms", "VM.Config.Options"),
        ("/vms", "VM.Config.CPU"),
        ("/vms", "VM.Config.Memory"),
        ("/vms", "VM.Config.Network"),
        ("/vms", "VM.Allocate"),
        ("/vms", "VM.Clone"),
        ("/vms", "VM.Config.Disk"),
        ("/vms", "VM.Config.HWType"),
        ("/vms", "VM.Config.Cloudinit"),
        ("/storage", "Datastore.AllocateSpace"),
        ("/storage", "Datastore.AllocateTemplate"),
        ("/sdn", "SDN.Use"),
    ]
    .into_iter()
    .filter(|(path, privilege)| !permissions.has(path, privilege))
    .map(|(path, privilege)| Missing {
        path: path.to_owned(),
        privilege,
    })
    .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    fn url(&self) -> String {
        if self.host.contains(':') {
            format!("https://[{}]:{}", self.host, self.port)
        } else {
            format!("https://{}:{}", self.host, self.port)
        }
    }
}

#[derive(Clone)]
pub struct Token {
    pub id: String,
    pub secret: String,
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Token({}, ***)", self.id)
    }
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum PveError {
    #[error("The node does not answer: {0}")]
    Unreachable(String),
    #[error("The certificate of the node changed. Its fingerprint is now {found}")]
    FingerprintMismatch { found: String },
    #[error("Proxmox does not accept the token")]
    Unauthorized,
    #[error("{0}")]
    Forbidden(String),
    #[error("Proxmox answered {status}: {message}")]
    Api { status: u16, message: String },
    #[error("Unexpected answer from the node: {0}")]
    Invalid(String),
}
