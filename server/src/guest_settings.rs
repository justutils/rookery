//! The part of the configuration of a guest that Rookery changes.

use serde::{Deserialize, Serialize};

use crate::pve::{GuestConfig, GuestId, GuestKind};

/// The least that Proxmox accepts, in MiB.
const LEAST_MEMORY: u32 = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub name: String,
    /// `None` when a container can use all of them.
    pub cores: Option<u32>,
    /// In MiB.
    pub memory: u32,
    /// In MiB. Only containers have it here.
    pub swap: Option<u32>,
    pub start_at_boot: bool,
    pub notes: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    Name,
    Cores,
    Memory,
    Tags,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Disk {
    pub name: String,
    pub value: String,
}

/// A field of the page.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Name,
    Cores,
    Memory,
    Swap,
    StartAtBoot,
    Notes,
    Tags,
}

impl Field {
    /// The options of Proxmox behind it.
    pub fn options(self) -> &'static [&'static str] {
        match self {
            Field::Name => &["name", "hostname"],
            Field::Cores => &["cores", "sockets"],
            Field::Memory => &["memory"],
            Field::Swap => &["swap"],
            Field::StartAtBoot => &["onboot"],
            Field::Notes => &["description"],
            Field::Tags => &["tags"],
        }
    }
}

fn name_option(guest: GuestId) -> &'static str {
    match guest.kind {
        GuestKind::Container => "hostname",
        GuestKind::Vm => "name",
    }
}

/// The name that the lists of Proxmox show.
pub fn listed_name(guest: GuestId, config: &GuestConfig) -> String {
    let name = config.values.get(name_option(guest));
    let name = name.filter(|name| !name.is_empty()).cloned();
    name.unwrap_or_else(|| match guest.kind {
        GuestKind::Container => format!("CT{}", guest.vmid),
        GuestKind::Vm => format!("VM {}", guest.vmid),
    })
}

pub fn settings(guest: GuestId, config: &GuestConfig) -> Settings {
    let text = |name: &str| config.values.get(name).cloned().unwrap_or_default();
    let number = |name: &str| config.values.get(name).and_then(|text| text.parse().ok());
    let container = guest.kind == GuestKind::Container;
    let memory = text("memory");
    let memory = memory.strip_prefix("current=").unwrap_or(&memory);
    let tags = text("tags");
    let tags = tags.split([';', ',', ' ']).filter(|tag| !tag.is_empty());
    Settings {
        name: text(name_option(guest)),
        // Without the option a VM has one, and a container has them all.
        cores: number("cores").or((!container).then_some(1)),
        memory: memory.parse().unwrap_or(512),
        swap: container.then(|| number("swap").unwrap_or(512)),
        start_at_boot: text("onboot") == "1",
        notes: text("description"),
        tags: tags.map(str::to_owned).collect(),
    }
}

/// Containers have none.
pub fn sockets(guest: GuestId, config: &GuestConfig) -> Option<u32> {
    let sockets = config.values.get("sockets");
    let sockets = sockets.and_then(|text| text.parse().ok()).unwrap_or(1);
    (guest.kind == GuestKind::Vm).then_some(sockets)
}

pub fn disks(config: &GuestConfig) -> Vec<Disk> {
    let kinds = [
        "rootfs", "mp", "scsi", "virtio", "sata", "ide", "efidisk", "tpmstate", "unused",
    ];
    let is_disk = |name: &str| {
        let kind = name.trim_end_matches(|c: char| c.is_ascii_digit());
        kinds.contains(&kind) && (kind.len() < name.len() || kind == "rootfs")
    };
    let options = config.values.iter().filter(|(name, _)| is_disk(name));
    options
        .map(|(name, value)| Disk {
            name: name.clone(),
            value: value.clone(),
        })
        .collect()
}

/// Checks only what changed: Proxmox may hold values that these rules would refuse.
pub fn check(before: &Settings, after: &Settings) -> Result<(), Wrong> {
    if after.name != before.name && !is_host_name(&after.name) {
        return Err(Wrong::Name);
    }
    if after.cores != before.cores && after.cores == Some(0) {
        return Err(Wrong::Cores);
    }
    if after.memory != before.memory && after.memory < LEAST_MEMORY {
        return Err(Wrong::Memory);
    }
    if after.tags != before.tags && !after.tags.iter().all(|tag| is_tag(tag)) {
        return Err(Wrong::Tags);
    }
    Ok(())
}

pub(crate) fn is_host_name(name: &str) -> bool {
    let is_label = |label: &str| {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(plain)
    };
    name.len() <= 255 && name.split('.').all(is_label)
}

fn is_tag(tag: &str) -> bool {
    let first = |c: char| c.is_ascii_alphanumeric() || c == '_';
    tag.starts_with(first) && tag.chars().all(|c| first(c) || "-+.".contains(c))
}

/// What to send to Proxmox: the new values, and the options to delete. Only what changed is
/// there, because each option has its own privilege.
pub fn changes(
    guest: GuestId,
    before: &Settings,
    after: &Settings,
) -> (Vec<(String, String)>, Vec<String>) {
    let (mut set, mut delete) = (Vec::new(), Vec::new());
    let mut change = |name: &str, changed: bool, value: Option<String>| {
        if !changed {
            return;
        }
        match value.filter(|value| !value.is_empty()) {
            Some(value) => set.push((name.to_owned(), value)),
            None => delete.push(name.to_owned()),
        }
    };
    let text = |number: u32| number.to_string();
    let container = guest.kind == GuestKind::Container;
    change(
        name_option(guest),
        after.name != before.name,
        Some(after.name.clone()),
    );
    change("cores", after.cores != before.cores, after.cores.map(text));
    change(
        "memory",
        after.memory != before.memory,
        Some(text(after.memory)),
    );
    let swap = after.swap.filter(|_| container);
    change(
        "swap",
        swap.is_some() && swap != before.swap,
        swap.map(text),
    );
    change(
        "onboot",
        after.start_at_boot != before.start_at_boot,
        Some(u8::from(after.start_at_boot).to_string()),
    );
    change(
        "description",
        after.notes != before.notes,
        Some(after.notes.clone()),
    );
    change(
        "tags",
        after.tags != before.tags,
        Some(after.tags.join(";")),
    );
    (set, delete)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTAINER: GuestId = GuestId {
        kind: GuestKind::Container,
        vmid: 102,
    };
    const VM: GuestId = GuestId {
        kind: GuestKind::Vm,
        vmid: 101,
    };

    fn config(values: &[(&str, &str)]) -> GuestConfig {
        let values = values.iter();
        GuestConfig {
            digest: "1".into(),
            values: values
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    fn pairs(changes: &[(&str, &str)]) -> Vec<(String, String)> {
        changes
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn settings_have_defaults() {
        let empty = config(&[]);
        let container = settings(CONTAINER, &empty);
        assert_eq!(
            (container.cores, container.memory, container.swap),
            (None, 512, Some(512))
        );
        let vm = settings(VM, &empty);
        assert_eq!((vm.cores, vm.memory, vm.swap), (Some(1), 512, None));
        assert_eq!(
            (sockets(VM, &empty), sockets(CONTAINER, &empty)),
            (Some(1), None)
        );
        let vm = settings(
            VM,
            &config(&[("memory", "current=4096"), ("tags", "a;b,c d")]),
        );
        assert_eq!(
            (vm.memory, vm.tags),
            (4096, ["a", "b", "c", "d"].map(String::from).to_vec())
        );
    }

    #[test]
    fn only_changes_are_sent() {
        let before = settings(
            VM,
            &config(&[("name", "one"), ("cores", "2"), ("tags", "a,b")]),
        );
        assert_eq!(changes(VM, &before, &before), (vec![], vec![]));
        let after = Settings {
            memory: 1024,
            start_at_boot: true,
            tags: vec!["a".into(), "c".into()],
            swap: Some(3),
            ..before.clone()
        };
        let expected = pairs(&[("memory", "1024"), ("onboot", "1"), ("tags", "a;c")]);
        assert_eq!(changes(VM, &before, &after), (expected, vec![]));
    }

    #[test]
    fn hostname_for_containers() {
        let before = settings(CONTAINER, &config(&[("hostname", "one")]));
        assert_eq!(before.name, "one");
        let after = Settings {
            name: "two".into(),
            ..before.clone()
        };
        let expected = pairs(&[("hostname", "two")]);
        assert_eq!(changes(CONTAINER, &before, &after).0, expected);
        assert_eq!(changes(VM, &before, &after).0, pairs(&[("name", "two")]));
    }

    #[test]
    fn no_limit_deletes_cores() {
        let before = settings(CONTAINER, &config(&[("cores", "2"), ("description", "x")]));
        let after = Settings {
            cores: None,
            notes: String::new(),
            ..before.clone()
        };
        let gone = vec!["cores".to_owned(), "description".to_owned()];
        assert_eq!(changes(CONTAINER, &before, &after), (vec![], gone));
    }

    #[test]
    fn only_new_values_are_checked() {
        let before = settings(
            CONTAINER,
            &config(&[("hostname", "odd_name"), ("tags", "é")]),
        );
        assert_eq!(check(&before, &before), Ok(()));
        let with = |change: fn(&mut Settings)| {
            let mut after = before.clone();
            change(&mut after);
            check(&before, &after)
        };
        assert_eq!(with(|new| new.name = "-a".into()), Err(Wrong::Name));
        assert_eq!(with(|new| new.name = "a..b".into()), Err(Wrong::Name));
        assert_eq!(with(|new| new.name = "a.b-1".into()), Ok(()));
        assert_eq!(with(|new| new.memory = 15), Err(Wrong::Memory));
        assert_eq!(with(|new| new.cores = Some(0)), Err(Wrong::Cores));
        assert_eq!(with(|new| new.tags = vec!["a;b".into()]), Err(Wrong::Tags));
        assert_eq!(with(|new| new.tags = vec!["a.b+c-d".into()]), Ok(()));
    }

    #[test]
    fn disks_are_found_by_name() {
        let all = config(&[
            ("rootfs", "a"),
            ("mp0", "b"),
            ("scsi1", "c"),
            ("scsihw", "virtio-scsi"),
            ("ide", "x"),
            ("ostype", "l26"),
        ]);
        let names: Vec<_> = disks(&all).into_iter().map(|disk| disk.name).collect();
        assert_eq!(names, ["mp0", "rootfs", "scsi1"]);
    }
}
