//! The privileges and the served calls are those of Proxmox, as its own files list them.

use std::collections::BTreeSet;

use rookery::gateway::{CALLS, Need, Privilege};
use serde_json::{Value, json};

fn census() -> Value {
    serde_json::from_str(include_str!("fixtures/pve-calls.json")).unwrap()
}

#[test]
fn privileges_are_those_of_proxmox() {
    let census = census();
    let known = census["privileges"].as_array().unwrap();
    let known: BTreeSet<_> = known.iter().map(|name| name.as_str().unwrap()).collect();
    let ours: BTreeSet<_> = Privilege::ALL.iter().map(|one| one.name()).collect();
    assert_eq!(ours, known);
    assert_eq!(Privilege::ALL.len(), 47);
    for privilege in Privilege::ALL {
        assert_eq!(Privilege::from_name(privilege.name()), Some(privilege));
    }
    assert_eq!(Privilege::from_name("VM.audit"), None);
}

#[test]
fn some_are_open() {
    let open = Privilege::ALL.iter().filter(|one| one.is_open());
    let open: BTreeSet<_> = open.map(|one| one.name()).collect();
    let expected = [
        "Datastore.AllocateSpace",
        "Datastore.Audit",
        "Sys.Audit",
        "Sys.PowerMgmt",
        "Sys.Syslog",
        "VM.Audit",
        "VM.Config.CPU",
        "VM.Config.Disk",
        "VM.Config.Memory",
        "VM.Config.Network",
        "VM.Config.Options",
        "VM.GuestAgent.Audit",
        "VM.PowerMgmt",
        "VM.Snapshot",
        "VM.Snapshot.Rollback",
    ];
    assert_eq!(open, BTreeSet::from(expected));
}

/// Proxmox lets every user ask these, and leaves out of the answer what they cannot see.
const FOR_ALL: &[&str] = &[
    "GET /access/permissions",
    "GET /cluster/resources",
    "GET /nodes",
    "GET /nodes/{node}/lxc",
    "GET /nodes/{node}/qemu",
    "GET /nodes/{node}/storage",
    "GET /nodes/{node}/tasks",
    "GET /nodes/{node}/tasks/{upid}/log",
    "GET /nodes/{node}/tasks/{upid}/status",
    "GET /version",
];

/// Proxmox asks the privilege for its whole cluster, which here is the one node of the address.
const OF_THE_NODE: &[&str] = &["GET /nodes/{node}/config"];

#[test]
fn calls_have_the_privilege_of_proxmox() {
    let census = census();
    let known = census["calls"].as_array().unwrap();
    for call in rookery::gateway::CALLS {
        let name = format!("{} {}", call.method, call.path);
        let found = known
            .iter()
            .find(|one| one["method"] == call.method.as_str() && one["path"] == call.path);
        let found = found.unwrap_or_else(|| panic!("{name} is not a call of Proxmox"));
        let ours = call.need.privileges();
        let ours: Vec<_> = ours.iter().map(|one| one.name()).collect();
        if found["check"].is_null() {
            assert_eq!(found["user"], "all", "{name}");
            assert!(FOR_ALL.contains(&&*name), "{name}");
            assert!(ours.is_empty(), "{name}");
        } else {
            let mut place = json!(call.need.path());
            if OF_THE_NODE.contains(&&*name) {
                assert_eq!(place, "/nodes/{node}", "{name}");
                place = json!("/");
            }
            assert_eq!(
                json!([place, ours]),
                json!([found["check"][1], found["check"][2]]),
                "{name}"
            );
        }
    }
}

#[test]
fn guide_lists_every_call() {
    let guide = include_str!("../../docs/api.md");
    let (guide, _) = guide.split_once("## Calls in the format of PDM").unwrap();
    let mut listed = BTreeSet::new();
    for row in guide.lines().filter_map(|line| line.strip_prefix("| `")) {
        let Some((call, rest)) = row.split_once('`') else {
            continue;
        };
        if !call.contains(" /") {
            continue;
        }
        let kinds: &[&str] = if call.contains("TYPE") {
            &["lxc", "qemu"]
        } else {
            &[""]
        };
        for kind in kinds {
            let call = call.replace("TYPE", kind);
            let served = CALLS
                .iter()
                .find(|one| format!("{} {}", one.method, one.path) == call);
            let served = served.unwrap_or_else(|| panic!("{call} is not served"));
            if let Need::Node(any) | Need::Guest(any) | Need::Everywhere(any) = &served.need
                && !call.ends_with("/config")
            {
                for privilege in any.iter().filter(|one| one.is_open()) {
                    let name = format!("`{}`", privilege.name());
                    assert!(rest.contains(&name), "{call} needs {name}");
                }
            }
            assert!(listed.insert(call));
        }
    }
    assert_eq!(listed.len(), CALLS.len());
}

/// What a call does is written once. The words and the IDs of a format stay in its folder.
#[test]
fn core_knows_no_format() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gateway/core");
    let mut read = 0;
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for word in [
            "to_api",
            "name_in_api",
            "Permission check failed",
            "PVEAPIToken",
            "PDMAPIToken",
        ] {
            assert!(!text.contains(word), "{word} in {}", path.display());
        }
        read += 1;
    }
    assert!(read >= 5);
}
