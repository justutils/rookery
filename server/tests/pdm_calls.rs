//! The calls in the format of PDM, compared with its description.

use serde_json::{Value, json};

fn description() -> Vec<Value> {
    serde_json::from_str(include_str!("../src/gateway/pdm-calls.json")).unwrap()
}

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
