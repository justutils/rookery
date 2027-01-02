use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::PveError;
use crate::secrets::Secret;

#[derive(Clone, Debug, Deserialize)]
pub struct Version {
    pub version: String,
}

impl Version {
    pub fn is_at_least(&self, minimum: &[u32]) -> bool {
        // Slices compare number by number, and a shorter one comes first.
        numbers(&self.version).as_slice() >= minimum
    }
}

fn numbers(text: &str) -> Vec<u32> {
    text.split(|c: char| !c.is_ascii_digit())
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

#[derive(Clone, Debug, Deserialize)]
pub struct NodeStatus {
    /// Seconds since the node started.
    pub uptime: u64,
    /// From 0 to 1, over all the cores.
    #[serde(default)]
    pub cpu: f64,
    #[serde(default)]
    cpuinfo: CpuInfo,
    #[serde(default)]
    pub memory: Space,
    #[serde(default)]
    pub rootfs: Space,
    #[serde(default)]
    pveversion: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct CpuInfo {
    cpus: u32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Space {
    pub used: u64,
    pub total: u64,
}

impl NodeStatus {
    pub fn cores(&self) -> u32 {
        self.cpuinfo.cpus
    }

    /// Proxmox writes it as "pve-manager/9.1.2/hash".
    pub fn version(&self) -> Option<String> {
        self.pveversion
            .as_deref()?
            .split('/')
            .nth(1)
            .map(str::to_owned)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestKind {
    Vm,
    Container,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GuestId {
    pub kind: GuestKind,
    pub vmid: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Guest {
    pub vmid: u32,
    pub name: String,
    pub kind: GuestKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuestStatus {
    pub vmid: u32,
    pub name: String,
    pub kind: GuestKind,
    pub running: bool,
    /// It is in the RAM and does nothing. Only a VM can be.
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub template: bool,
    #[serde(default)]
    pub uptime: u64,
    /// From 0 to 1, over its cores.
    #[serde(default)]
    pub cpu: f64,
    /// A limit can be a part of a core.
    #[serde(default)]
    pub cores: f64,
    #[serde(default)]
    pub memory_used: u64,
    #[serde(default)]
    pub memory_total: u64,
    #[serde(default)]
    pub tags: Vec<String>,
    /// What Proxmox is doing to it, for example "backup".
    #[serde(default)]
    pub lock: Option<String>,
}

impl GuestStatus {
    /// Its RAM is on the disk, and a start takes it up again.
    pub fn is_hibernated(&self) -> bool {
        self.kind == GuestKind::Vm && !self.running && self.lock.as_deref() == Some("suspended")
    }

    pub fn id(&self) -> GuestId {
        GuestId {
            kind: self.kind,
            vmid: self.vmid,
        }
    }
}

/// The options of a guest as Proxmox writes them.
#[derive(Clone, Debug, Default)]
pub struct GuestConfig {
    /// Changes when anything in the configuration changes.
    pub digest: String,
    pub values: BTreeMap<String, String>,
}

/// A network card seen from inside a guest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub mac: String,
    pub addresses: Vec<IpAddr>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub name: String,
    pub description: String,
    pub time: Option<i64>,
    pub parent: Option<String>,
    /// It also holds the RAM of a running VM.
    pub memory: bool,
}

#[derive(Clone, Debug)]
pub enum TaskState {
    Running,
    /// The message is what Proxmox wrote as the outcome.
    Ended {
        outcome: Outcome,
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storage {
    #[serde(alias = "storage")]
    pub name: String,
    #[serde(alias = "type")]
    pub kind: String,
    #[serde(default, deserialize_with = "perl_bool")]
    pub shared: bool,
    #[serde(default)]
    pub used: u64,
    #[serde(default)]
    pub total: u64,
    /// What Proxmox allows on it, with commas in between.
    #[serde(default)]
    pub content: String,
}

impl Storage {
    pub fn holds(&self, what: Holds) -> bool {
        let mut content = self.content.split(',').map(str::trim);
        content.any(|one| what.names().contains(&one))
    }
}

/// What a storage can have on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    /// The disks of containers.
    Containers,
    /// The disks of VMs.
    Vms,
    /// What containers are made from.
    Templates,
    /// ISO files.
    Images,
}

impl Holds {
    /// Newer nodes have other names for the disks.
    pub(super) fn names(self) -> &'static [&'static str] {
        match self {
            Holds::Containers => &["rootdir", "ct-vol"],
            Holds::Vms => &["images", "vm-vol"],
            Holds::Templates => &["vztmpl"],
            Holds::Images => &["iso"],
        }
    }
}

/// A file of a storage, for example `local:iso/debian.iso`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volume {
    #[serde(alias = "volid")]
    pub id: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Bridge {
    pub name: String,
    pub vlan_aware: bool,
    pub comment: String,
}

/// A template that Proxmox offers for download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Official {
    #[serde(alias = "template")]
    pub name: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub headline: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Range {
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl Range {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Range::Hour => "hour",
            Range::Day => "day",
            Range::Week => "week",
            Range::Month => "month",
            Range::Year => "year",
        }
    }
}

/// One row of the history. A value is missing when the node was off.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub time: i64,
    pub cpu: Option<f64>,
    #[serde(alias = "maxcpu")]
    pub cores: Option<f64>,
    #[serde(alias = "memused")]
    pub memory_used: Option<f64>,
    #[serde(alias = "memtotal")]
    pub memory_total: Option<f64>,
    /// Bytes per second.
    #[serde(alias = "netin")]
    pub net_in: Option<f64>,
    #[serde(alias = "netout")]
    pub net_out: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Running,
    Ok,
    Warning,
    Failed,
}

impl Outcome {
    fn of(text: &str) -> Outcome {
        match text {
            "OK" => Outcome::Ok,
            "RUNNING" => Outcome::Running,
            text if text.starts_with("WARNINGS: ") => Outcome::Warning,
            _ => Outcome::Failed,
        }
    }
}

/// What someone wrote about a node. All of it can be missing.
#[derive(Debug, Deserialize)]
pub struct NodeNotes {
    #[serde(default)]
    pub description: String,
    pub digest: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Task {
    pub upid: String,
    pub kind: String,
    /// What the task works on, for example the ID of a guest. It can be empty.
    pub target: String,
    pub user: String,
    pub started: i64,
    pub ended: Option<i64>,
    pub outcome: Outcome,
    /// What Proxmox wrote as the outcome.
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Error,
    Warning,
    Info,
}

impl Level {
    /// The least severe priority of the journal that belongs to this level.
    pub(super) fn priority(self) -> u8 {
        match self {
            Level::Error => 3,
            Level::Warning => 4,
            Level::Info => 6,
        }
    }

    fn of(priority: u8) -> Level {
        match priority {
            0..=3 => Level::Error,
            4 => Level::Warning,
            _ => Level::Info,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct LogEntry {
    /// Missing on nodes that send whole lines, where the message holds everything.
    pub time: Option<i64>,
    pub source: String,
    pub message: String,
    pub level: Option<Level>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    #[serde(alias = "Package")]
    pub name: String,
    #[serde(default, alias = "Title")]
    pub title: String,
    /// Missing when the update brings in a new package.
    #[serde(alias = "OldVersion")]
    pub old: Option<String>,
    #[serde(alias = "Version")]
    pub new: String,
    #[serde(default, alias = "Origin")]
    pub origin: String,
}

/// For each path, the privileges and whether they also apply below it.
#[derive(Clone, Debug, Deserialize)]
pub struct Permissions(HashMap<String, HashMap<String, Value>>);

impl Permissions {
    pub fn has(&self, path: &str, privilege: &str) -> bool {
        if let Some(privileges) = self.0.get(path) {
            return privileges.contains_key(privilege);
        }
        // Proxmox lists the effective privileges, so the closest path above decides.
        let mut parent = path;
        while let Some((above, _)) = parent.rsplit_once('/') {
            parent = above;
            let key = if above.is_empty() { "/" } else { above };
            if let Some(privileges) = self.0.get(key) {
                return privileges.get(privilege).is_some_and(is_true);
            }
        }
        false
    }
}

/// Perl has no booleans, so the API uses 1, "1" and true.
fn is_true(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_i64() != Some(0),
        Value::String(text) => !text.is_empty() && text != "0",
        _ => false,
    }
}

pub(super) fn perl_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Ok(is_true(&Value::deserialize(deserializer)?))
}

pub(super) fn integer<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    let number = match Value::deserialize(deserializer)? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    };
    number.ok_or_else(|| serde::de::Error::custom("expected a number"))
}

pub(super) fn perl_number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let number = match Value::deserialize(deserializer)? {
        Value::Number(number) => number.as_u64().and_then(|number| number.try_into().ok()),
        Value::String(text) => text.parse().ok(),
        _ => None,
    };
    number.ok_or_else(|| serde::de::Error::custom("expected a number"))
}

#[derive(Deserialize)]
pub(super) struct PerlNumber(#[serde(deserialize_with = "perl_number")] pub u32);

fn perl_decimal<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Number(number) => number.as_f64().unwrap_or(0.0),
        Value::String(text) => text.parse().unwrap_or(0.0),
        _ => 0.0,
    })
}

#[derive(Deserialize)]
pub(super) struct ClusterEntry {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(default, deserialize_with = "perl_bool")]
    pub local: bool,
}

#[derive(Deserialize)]
pub(super) struct GuestEntry {
    #[serde(deserialize_with = "perl_number")]
    pub vmid: u32,
    #[serde(default)]
    pub name: Option<String>,
    pub status: String,
    #[serde(default)]
    qmpstatus: Option<String>,
    #[serde(default, deserialize_with = "perl_bool")]
    template: bool,
    #[serde(default)]
    uptime: u64,
    #[serde(default, deserialize_with = "perl_decimal")]
    cpu: f64,
    #[serde(default, deserialize_with = "perl_decimal")]
    cpus: f64,
    #[serde(default)]
    mem: u64,
    #[serde(default)]
    maxmem: u64,
    #[serde(default)]
    tags: Option<String>,
    #[serde(default)]
    lock: Option<String>,
}

impl GuestEntry {
    pub fn into_status(self, kind: GuestKind) -> GuestStatus {
        GuestStatus {
            vmid: self.vmid,
            name: self.name.unwrap_or_default(),
            kind,
            running: self.status == "running",
            paused: matches!(
                self.qmpstatus.as_deref(),
                Some("paused" | "suspended" | "prelaunch")
            ),
            template: self.template,
            uptime: self.uptime,
            cpu: self.cpu,
            cores: self.cpus,
            memory_used: self.mem,
            memory_total: self.maxmem,
            tags: self.tags.as_deref().map(split_tags).unwrap_or_default(),
            lock: self.lock.filter(|lock| !lock.is_empty()),
        }
    }
}

/// Proxmox accepts all these separators.
pub(crate) fn split_tags(text: &str) -> Vec<String> {
    text.split([';', ',', ' '])
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The options can be numbers or text. Rookery only reads them and sends them back as text.
pub(crate) fn into_config(options: BTreeMap<String, Value>) -> GuestConfig {
    let mut values: BTreeMap<_, _> = options
        .into_iter()
        .filter_map(|(name, value)| match value {
            Value::String(text) => Some((name, text)),
            Value::Number(number) => Some((name, number.to_string())),
            Value::Bool(yes) => Some((name, u8::from(yes).to_string())),
            _ => None,
        })
        .collect();
    let digest = values.remove("digest").unwrap_or_default();
    GuestConfig { digest, values }
}

#[derive(Deserialize)]
pub(super) struct PendingEntry {
    pub key: String,
    #[serde(default)]
    pending: Value,
    #[serde(default)]
    delete: Value,
}

impl PendingEntry {
    pub fn is_waiting(&self) -> bool {
        !self.pending.is_null() || is_true(&self.delete)
    }
}

#[derive(Deserialize)]
pub(super) struct AgentAnswer<T> {
    pub result: T,
}

#[derive(Deserialize)]
pub(super) struct InterfaceEntry {
    #[serde(default)]
    name: String,
    #[serde(default, rename = "hardware-address")]
    mac: String,
    #[serde(default, rename = "ip-addresses")]
    addresses: Vec<AddressEntry>,
}

#[derive(Deserialize)]
struct AddressEntry {
    #[serde(default, rename = "ip-address")]
    address: String,
}

impl From<InterfaceEntry> for Interface {
    fn from(entry: InterfaceEntry) -> Interface {
        let addresses = entry.addresses.iter();
        Interface {
            name: entry.name,
            mac: entry.mac.to_ascii_uppercase(),
            // The address can have the name of the card after it.
            addresses: addresses
                .filter_map(|entry| entry.address.split('%').next()?.parse().ok())
                .collect(),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct SnapshotEntry {
    pub name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    snaptime: Option<i64>,
    #[serde(default)]
    parent: Option<String>,
    #[serde(default, deserialize_with = "perl_bool")]
    vmstate: bool,
}

impl From<SnapshotEntry> for Snapshot {
    fn from(entry: SnapshotEntry) -> Snapshot {
        Snapshot {
            name: entry.name,
            description: entry.description.trim_end().to_owned(),
            time: entry.snaptime,
            parent: entry.parent,
            memory: entry.vmstate,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FeatureEntry {
    #[serde(default, deserialize_with = "perl_bool")]
    pub has_feature: bool,
}

#[derive(Deserialize)]
pub(super) struct TaskStatusEntry {
    status: String,
    #[serde(default)]
    exitstatus: Option<String>,
}

impl From<TaskStatusEntry> for TaskState {
    fn from(entry: TaskStatusEntry) -> TaskState {
        if entry.status == "running" {
            return TaskState::Running;
        }
        let message = entry.exitstatus.unwrap_or_default();
        TaskState::Ended {
            outcome: Outcome::of(&message),
            message,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct LineEntry {
    #[serde(default)]
    pub t: String,
}

#[derive(Deserialize)]
pub(super) struct StorageEntry {
    #[serde(default, deserialize_with = "perl_bool")]
    pub active: bool,
    #[serde(flatten)]
    pub storage: Storage,
}

#[derive(Deserialize)]
pub(super) struct BridgeEntry {
    iface: String,
    #[serde(default, deserialize_with = "perl_bool")]
    bridge_vlan_aware: bool,
    #[serde(default)]
    comments: Option<String>,
}

impl From<BridgeEntry> for Bridge {
    fn from(entry: BridgeEntry) -> Bridge {
        Bridge {
            name: entry.iface,
            vlan_aware: entry.bridge_vlan_aware,
            comment: entry.comments.unwrap_or_default().trim().to_owned(),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct TaskEntry {
    upid: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    id: Option<String>,
    user: String,
    starttime: i64,
    #[serde(default)]
    pub endtime: Option<i64>,
    #[serde(default)]
    status: Option<String>,
}

impl From<TaskEntry> for Task {
    fn from(entry: TaskEntry) -> Task {
        let message = entry.status.unwrap_or_default();
        Task {
            upid: entry.upid,
            kind: entry.kind,
            target: entry.id.unwrap_or_default(),
            user: entry.user,
            started: entry.starttime,
            ended: entry.endtime,
            // A node can leave the state of a running task out.
            outcome: match entry.endtime {
                None if message.is_empty() => Outcome::Running,
                _ => Outcome::of(&message),
            },
            message,
        }
    }
}

/// One record of the structured journal. `ty` is there only when it is not a message.
#[derive(Deserialize)]
pub(super) struct JournalRecord {
    #[serde(default)]
    ty: Option<String>,
    /// Microseconds.
    #[serde(default)]
    t: Option<i64>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    p: Option<u8>,
    #[serde(default)]
    msg: Option<String>,
    /// A place in the log.
    #[serde(default)]
    c: Option<String>,
}

impl JournalRecord {
    pub fn cursor(&self) -> Option<String> {
        self.c.clone()
    }

    pub fn into_entry(self) -> Option<LogEntry> {
        let other = matches!(
            self.ty.as_deref(),
            Some("cursor" | "host" | "reboot" | "identifiers" | "units")
        );
        (!other).then(|| LogEntry {
            time: self.t.map(|time| time / 1_000_000),
            source: self.id.unwrap_or_default(),
            message: self.msg.unwrap_or_default(),
            level: Some(Level::of(self.p.unwrap_or(6))),
        })
    }
}

#[derive(Deserialize)]
pub(super) struct VersionEntry {
    #[serde(rename = "Package")]
    package: String,
    #[serde(default, rename = "CurrentState")]
    state: String,
    #[serde(default, rename = "RunningKernel")]
    running_kernel: Option<String>,
}

/// The newest installed kernel, if it is newer than the running one.
pub(super) fn waiting_kernel(packages: &[VersionEntry]) -> Option<String> {
    let running = packages
        .iter()
        .find_map(|entry| entry.running_kernel.as_deref())?;
    let newest = packages
        .iter()
        .filter(|entry| entry.state == "Installed")
        .filter_map(|entry| kernel_release(&entry.package))
        .max_by_key(|release| kernel_number(release))?;
    (kernel_number(newest) > kernel_number(running)).then(|| newest.to_owned())
}

/// Packages such as proxmox-kernel-6.17 only point to the newest kernel of a series.
fn kernel_release(package: &str) -> Option<&str> {
    let name = package
        .strip_prefix("proxmox-kernel-")
        .or_else(|| package.strip_prefix("pve-kernel-"))?;
    let name = name.strip_suffix("-signed").unwrap_or(name);
    let version = name.strip_suffix("-pve")?;
    version
        .starts_with(|c: char| c.is_ascii_digit())
        .then_some(name)
}

fn kernel_number(release: &str) -> Vec<u32> {
    numbers(release.trim_end_matches("-pve"))
}

/// The answer to a login.
#[derive(Debug)]
pub struct Login {
    pub ticket: Secret,
    pub csrf: Secret,
    /// The second factors it still asks for. The ticket is then only good for answering.
    pub factors: Option<Factors>,
}

/// The ones that Rookery can answer.
#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Factors {
    #[serde(default)]
    pub totp: bool,
}

#[derive(Deserialize)]
pub(super) struct LoginEntry {
    ticket: Secret,
    #[serde(rename = "CSRFPreventionToken")]
    csrf: Secret,
    #[serde(rename = "NeedTFA", default)]
    second: Option<Value>,
}

impl TryFrom<LoginEntry> for Login {
    type Error = PveError;

    fn try_from(entry: LoginEntry) -> Result<Login, PveError> {
        let LoginEntry {
            ticket,
            csrf,
            second,
        } = entry;
        let asks = ticket.as_str().starts_with("PVE:!tfa!") || second.is_some();
        // For example `PVE:!tfa!{"totp"%3Atrue}:68F7BB2C::…`.
        let read = || {
            let text = ticket.as_str().split(':').nth(1)?.strip_prefix("!tfa!")?;
            serde_json::from_str(&crate::gateway::unescape(text)?).ok()
        };
        let factors = match asks {
            true => Some(read().ok_or_else(|| {
                PveError::Invalid("the second factor is not readable".to_owned())
            })?),
            false => None,
        };
        Ok(Login {
            ticket,
            csrf,
            factors,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        let version = |text: &str| Version {
            version: text.to_owned(),
        };
        assert!(version("9.1.2").is_at_least(&[9, 1]));
        assert!(version("9.1").is_at_least(&[9, 1]));
        assert!(version("9.10").is_at_least(&[9, 2]));
        assert!(version("10.0~beta").is_at_least(&[9, 1]));
        assert!(!version("9.0.11").is_at_least(&[9, 1]));
        assert!(!version("8.4").is_at_least(&[9, 1]));
        assert!(version("9.2.4").is_at_least(&[9, 2, 4]));
        assert!(version("9.2.10").is_at_least(&[9, 2, 4]));
        assert!(!version("9.2.3").is_at_least(&[9, 2, 4]));
        assert!(!version("9.2").is_at_least(&[9, 2, 4]));
    }
}
