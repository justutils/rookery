//! The privileges and the served calls are those of Proxmox, as its own files list them.

use std::collections::BTreeSet;

use rookery::gateway::Privilege;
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
fn thirteen_are_open() {
    let open = Privilege::ALL.iter().filter(|one| one.is_open());
    let open: BTreeSet<_> = open.map(|one| one.name()).collect();
    let expected = [
        "Datastore.Audit",
        "Sys.Audit",
        "Sys.PowerMgmt",
        "Sys.Syslog",
        "VM.Audit",
        "VM.Config.CPU",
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
            assert_eq!(
                json!([call.need.path(), ours]),
                json!([found["check"][1], found["check"][2]]),
                "{name}"
            );
        }
    }
}
