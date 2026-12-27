//! The privileges and the served calls are those of Proxmox, as its own files list them.

use std::collections::BTreeSet;

use rookery::gateway::Privilege;
use serde_json::Value;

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
