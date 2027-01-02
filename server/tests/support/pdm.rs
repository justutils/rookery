//! What the tests of the format of PDM share.

use serde_json::{Value, json};

use super::fake_pve::FakePve;

pub fn description() -> Vec<Value> {
    serde_json::from_str(include_str!("../../src/gateway/pdm-calls.json")).unwrap()
}

/// Compares an answer with the description of its call: every field that is needed, none that
/// is unknown, each with its type.
pub fn check(route: &str, data: &Value) {
    let (method, path) = route.split_once(' ').unwrap();
    let all = description();
    let call = all
        .iter()
        .find(|call| call["method"] == method && call["path"] == path);
    let kind = &call.unwrap_or_else(|| panic!("{route} is not in PDM"))["returns"];
    if let Err(text) = compare(data, kind) {
        panic!("{route}: {text}\n{data:#}");
    }
}

fn compare(value: &Value, kind: &Value) -> Result<(), String> {
    let right = match kind {
        Value::Array(items) => {
            let list = value.as_array().ok_or("not a list")?;
            return list.iter().try_for_each(|one| compare(one, &items[0]));
        }
        Value::Object(fields) => match fields.get("|") {
            Some(choices) => {
                // The kind of a resource is in `type`, and the description leaves it out.
                let mut plain = value.clone();
                if let Some(fields) = plain.as_object_mut() {
                    fields.remove("type");
                }
                let choices = choices.as_array().unwrap();
                return if choices.iter().any(|one| compare(&plain, one).is_ok()) {
                    Ok(())
                } else {
                    Err(format!("no choice for {value}"))
                };
            }
            None => return object(value, fields),
        },
        kind => match kind.as_str().unwrap() {
            "b" => value.is_boolean(),
            "i" => value.is_i64() || value.is_u64(),
            "n" => value.is_number(),
            "s" => value.is_string(),
            "0" => value.is_null(),
            _ => true,
        },
    };
    if right {
        Ok(())
    } else {
        Err(format!("{value} is not {kind}"))
    }
}

fn object(value: &Value, fields: &serde_json::Map<String, Value>) -> Result<(), String> {
    let object = value.as_object().ok_or("not an object")?;
    for name in fields.keys().filter(|name| !name.ends_with('?')) {
        if !object.contains_key(name) {
            return Err(format!("{name} is missing"));
        }
    }
    for (name, value) in object {
        let field = fields.iter().find(|(field, _)| {
            let field = field.trim_end_matches('?');
            match field.strip_suffix('#') {
                Some(start) => name.strip_prefix(start).is_some_and(|rest| {
                    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
                }),
                None => name == field,
            }
        });
        let (_, kind) = field.ok_or_else(|| format!("{name} is unknown"))?;
        compare(value, kind).map_err(|text| format!("{name}: {text}"))?;
    }
    Ok(())
}

/// Answers of a node that the other tests do not need, or need shorter.
pub fn complete(fake: &FakePve, node: &str) {
    for (kind, vmid) in [("lxc", 102), ("qemu", 101)] {
        let path = format!("/nodes/{node}/{kind}/{vmid}");
        let status = json!({
            "vmid": vmid, "name": format!("guest-{vmid}"), "status": "running", "uptime": 60,
            "cpu": 0.5, "cpus": 2, "mem": 1000, "maxmem": 2000, "ha": { "managed": 0 },
            "template": "", "tags": "a;b", "agent": 1, "not-in-pdm": 5, "lock": null,
        });
        fake.respond("GET", &format!("{path}/status/current"), 200, status);
        let history = json!([
            { "time": 1_800_000_000, "cpu": 0.5, "maxcpu": 2, "mem": 1000.5, "maxmem": 2000,
              "disk": 5, "maxdisk": 10, "netin": 1.5, "netout": 2, "diskread": 3,
              "diskwrite": 4, "memhost": 7 },
            { "time": 1_800_000_060 },
        ]);
        fake.respond("GET", &format!("{path}/rrddata"), 200, history);
    }
    let status = json!({
        "uptime": 5, "idle": 0, "cpu": 0.05, "wait": 0, "ksm": { "shared": 0 },
        "pveversion": "pve-manager/9.1.2/redacted", "loadavg": ["0.10", "0.20", "0.30"],
        "memory": { "total": 8, "used": 2, "free": 6, "available": 5 },
        "cpuinfo": { "cores": 4, "cpus": 8, "sockets": 1, "model": "redacted", "mhz": "800" },
        "rootfs": { "total": 10, "used": 2, "free": 8, "avail": 7 },
        "boot-info": { "mode": "efi", "secureboot": 0 },
        "current-kernel": { "machine": "x86_64", "release": "7", "sysname": "Linux",
                            "version": "redacted" },
    });
    fake.respond("GET", &format!("/nodes/{node}/status"), 200, status);
    let config = json!({ "description": "notes\n", "digest": "a".repeat(40) });
    fake.respond("GET", &format!("/nodes/{node}/config"), 200, config);
    let updates = json!([{
        "Arch": "amd64", "Description": "redacted", "OldVersion": "5.2.37-2", "Origin": "Debian",
        "Package": "bash", "Priority": "required", "Section": "shells", "Title": "redacted",
        "Version": "5.2.37-2+deb13u1",
    }]);
    fake.respond("GET", &format!("/nodes/{node}/apt/update"), 200, updates);
    let package = json!({ "action": "upgrade", "arch": "amd64", "package": "bash",
        "old-version": "5.2.37-1", "new-version": "5.2.37-2", "automatic": 0 });
    let entry = json!({ "package": "bash", "version": "5.2.37-2", "distributions": "trixie",
        "changes": "  * redacted", "urgency": "medium", "maintainer": "redacted" });
    let changes = json!([{ "source": "bash", "packages": [package], "entries": [entry] }]);
    let history = json!([{ "start-time": 1_799_000_000, "end-time": 1_799_000_060,
        "start-index": 0, "command-line": "apt-get dist-upgrade", "packages": [package] }]);
    // The digest of a file is a list of bytes here, and PDM has a text.
    let repositories = json!({ "digest": "00ff", "errors": [], "infos": [
        { "index": "0", "kind": "origin", "message": "Debian", "path": "/etc/apt/x.sources" },
    ], "standard-repos": [{ "handle": "enterprise", "name": "Enterprise", "description": "x",
        "status": 0 }], "files": [{ "digest": [0, 255], "file-type": "sources",
        "path": "/etc/apt/x.sources", "repositories": [{ "Components": ["main"], "Enabled": 1,
            "FileType": "sources", "Suites": ["trixie"], "Types": ["deb"],
            "URIs": ["http://deb.debian.org/debian"] }] }] });
    for (name, answer) in [
        ("history", history),
        ("transaction-changelogs", changes),
        ("installed-changelog", json!([entry])),
        ("termlog", json!("Setting up bash\r\n")),
        ("repositories", repositories),
    ] {
        fake.respond("GET", &format!("/nodes/{node}/apt/{name}"), 200, answer);
    }
}
