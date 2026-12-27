use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestKind {
    Vm,
    Container,
}

#[derive(Clone, Debug, Serialize)]
pub struct Guest {
    pub vmid: u32,
    pub name: String,
    pub kind: GuestKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestStatus {
    pub vmid: u32,
    pub name: String,
    pub kind: GuestKind,
    pub running: bool,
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

fn perl_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Ok(is_true(&Value::deserialize(deserializer)?))
}

fn perl_number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let number = match Value::deserialize(deserializer)? {
        Value::Number(number) => number.as_u64().and_then(|number| number.try_into().ok()),
        Value::String(text) => text.parse().ok(),
        _ => None,
    };
    number.ok_or_else(|| serde::de::Error::custom("expected a number"))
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
    #[serde(default, deserialize_with = "perl_bool")]
    pub template: bool,
}

impl GuestEntry {
    pub fn into_status(self, kind: GuestKind) -> GuestStatus {
        GuestStatus {
            vmid: self.vmid,
            name: self.name.unwrap_or_default(),
            kind,
            running: self.status == "running",
        }
    }
}

#[derive(Deserialize)]
pub(super) struct StorageEntry {
    #[serde(default, deserialize_with = "perl_bool")]
    pub active: bool,
    #[serde(flatten)]
    pub storage: Storage,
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
        let outcome = match message.as_str() {
            "OK" => Outcome::Ok,
            "RUNNING" => Outcome::Running,
            text if text.starts_with("WARNINGS: ") => Outcome::Warning,
            _ => Outcome::Failed,
        };
        Task {
            upid: entry.upid,
            kind: entry.kind,
            target: entry.id.unwrap_or_default(),
            user: entry.user,
            started: entry.starttime,
            ended: entry.endtime,
            outcome,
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
}

impl JournalRecord {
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
