use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize)]
pub struct Version {
    pub version: String,
}

impl Version {
    pub fn is_at_least(&self, major: u32, minor: u32) -> bool {
        let mut numbers = self
            .version
            .split(|c: char| !c.is_ascii_digit())
            .map(|part| part.parse().unwrap_or(0));
        let found = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
        found >= (major, minor)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct NodeStatus {
    /// Seconds since the node started.
    pub uptime: u64,
    #[serde(default)]
    pveversion: Option<String>,
}

impl NodeStatus {
    /// Proxmox writes it as "pve-manager/9.1.2/hash".
    pub fn version(&self) -> Option<String> {
        self.pveversion
            .as_deref()?
            .split('/')
            .nth(1)
            .map(str::to_owned)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        let version = |text: &str| Version {
            version: text.to_owned(),
        };
        assert!(version("9.1.2").is_at_least(9, 1));
        assert!(version("9.10").is_at_least(9, 2));
        assert!(version("10.0~beta").is_at_least(9, 1));
        assert!(!version("9.0.11").is_at_least(9, 1));
        assert!(!version("8.4").is_at_least(9, 1));
    }
}
