//! The calls in the format of PDM, compared with its description.

mod support;

use std::collections::BTreeSet;

use rookery::gateway::{CALLS, ONE_NODE, ROUTES};
use serde_json::{Value, json};
use support::pdm::description;

#[test]
fn description_is_that_of_pdm() {
    let all = description();
    assert_eq!(all.len(), 324);
    let key = |call: &Value| {
        format!(
            "{} {}",
            call["path"].as_str().unwrap(),
            call["method"].as_str().unwrap()
        )
    };
    assert!(all.is_sorted_by_key(key));
    let start = all.iter().find(|call| {
        call["method"] == "POST" && call["path"] == "/pve/remotes/{remote}/lxc/{vmid}/start"
    });
    let start = start.unwrap();
    assert_eq!(start["returns"], "s");
    assert_eq!(start["perm"]["privs"], json!(["Resource.PowerManagement"]));
    // PDM creates and deletes no guest, so its format has no place for it.
    for call in &all {
        let path = call["path"].as_str().unwrap();
        let guest = ["/lxc", "/qemu", "/{vmid}"]
            .iter()
            .any(|end| path.ends_with(end));
        assert!(!guest || call["method"] == "GET", "{call}");
    }
}

/// The names between braces are parts of the address.
fn places(path: &str) -> Vec<&str> {
    let parts = path.split('/').filter_map(|part| part.strip_prefix('{'));
    parts.map(|part| part.trim_end_matches('}')).collect()
}

#[test]
fn routes_are_those_of_pdm() {
    let all = description();
    for route in ROUTES {
        let name = format!("{} {}", route.method, route.path);
        let found = all.iter().find(|call| {
            call["method"] == route.method.as_str() && call["path"].as_str() == Some(route.path)
        });
        let known = found.unwrap_or_else(|| panic!("{name} is not in PDM"));
        let params = known["params"].as_object();
        let has = |param: &str| {
            params.is_some_and(|all| all.keys().any(|one| one.trim_end_matches('?') == param))
        };
        for param in route.params {
            assert!(has(param), "{name} has no parameter {param}");
        }
        // What PDM asks for must be accepted.
        for needed in params.into_iter().flat_map(|all| all.keys()) {
            let served = route.params.contains(&needed.as_str())
                || places(route.path).contains(&needed.as_str());
            assert!(needed.ends_with('?') || served, "{name} needs {needed}");
        }
        let Some(path) = route.call else {
            assert_eq!(route.method, "GET", "{name} changes nothing");
            continue;
        };
        let mut core = ONE_NODE.iter().chain(CALLS);
        let core = core.any(|call| call.method == route.method && call.path == path);
        assert!(core, "{name} has no call in the core");
    }
}

#[test]
fn guide_lists_every_call() {
    let guide = include_str!("../../docs/api.md");
    let (_, guide) = guide
        .split_once("## Calls in the format of PDM")
        .expect("the guide has this part");
    let mut listed = BTreeSet::new();
    for row in guide.lines().filter_map(|line| line.strip_prefix("| `")) {
        let (call, _) = row.split_once('`').unwrap();
        let kinds: &[&str] = if call.contains("TYPE") {
            &["lxc", "qemu"]
        } else {
            &[""]
        };
        for kind in kinds {
            assert!(listed.insert(call.replace("TYPE", kind)), "{call} is twice");
        }
    }
    let served = ROUTES.iter();
    let served: BTreeSet<_> = served
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    assert_eq!(listed, served);
}
