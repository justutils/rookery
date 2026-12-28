//! Names of the nodes and IDs of the guests, as the clients of the API see them.
//!
//! Each node has a prefix, and guest 100 of the node with prefix 2 is 2000100. So every
//! ID belongs to one guest, although the nodes know nothing of each other.

use crate::nodes::Node;

/// The real ID has six digits in the ID of the API.
const STEP: u32 = 1_000_000;
const FIRST_VMID: u32 = 100;

/// The tasks whose ID is the one of a guest. Those of `qm` and `vz` are not listed.
const GUEST_TASKS: &[&str] = &[
    "hamigrate",
    "hastart",
    "hastop",
    "move_volume",
    "pull_file",
    "push_file",
    "resize",
    "spiceproxy",
    "vncproxy",
];
/// The tasks whose ID is a guest and a storage, such as `100@local`.
const VOLUME_TASKS: &[&str] = &["imgdel", "prunebackups"];

pub fn to_api(prefix: u16, vmid: u32) -> Option<u32> {
    (FIRST_VMID..STEP)
        .contains(&vmid)
        .then(|| u32::from(prefix) * STEP + vmid)
}

/// The real ID, only if `id` is written as Proxmox does and has the prefix of the node.
pub fn to_real(prefix: u16, id: &str) -> Option<u32> {
    let number: u32 = id.parse().ok()?;
    let vmid = number.checked_sub(u32::from(prefix) * STEP)?;
    (to_api(prefix, vmid)? == number && number.to_string() == id).then_some(vmid)
}

/// The nodes that the API serves, each with a name of its own.
#[derive(Clone, Debug)]
pub struct Map {
    nodes: Vec<Node>,
}

impl Map {
    /// When two nodes have the same name, only the one added first is served.
    pub fn new(mut nodes: Vec<Node>) -> Map {
        nodes.sort_by_key(|node| node.id);
        let mut served: Vec<Node> = Vec::new();
        for node in nodes {
            let taken = |other: &Node| other.name_in_api().eq_ignore_ascii_case(node.name_in_api());
            if !served.iter().any(taken) {
                served.push(node);
            }
        }
        Map { nodes: served }
    }

    pub fn served(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter()
    }

    pub fn node(&self, api_name: &str) -> Option<&Node> {
        self.served().find(|node| node.name_in_api() == api_name)
    }

    pub fn name(&self, node_id: i64) -> Option<&str> {
        let node = self.served().find(|node| node.id == node_id)?;
        Some(node.name_in_api())
    }

    /// Nothing for a task of a guest whose ID is too large for the API.
    pub fn upid_to_api(&self, node: &Node, upid: &str) -> Option<String> {
        upid_to_api(node, upid)
    }

    /// The node of a task, and the ID that the node gave it.
    pub fn upid_to_real(&self, upid: &str) -> Option<(i64, String)> {
        let node = self.node(upid.split(':').nth(1)?)?;
        let real = rewrite(upid, &node.pve_node, |id| {
            Some(to_real(node.api_prefix, id)?.to_string())
        });
        Some((node.id, real?))
    }
}

fn upid_to_api(node: &Node, upid: &str) -> Option<String> {
    rewrite(upid, node.name_in_api(), |id| {
        Some(to_api(node.api_prefix, id.parse().ok()?)?.to_string())
    })
}

/// The words that stand before the ID of a guest in the texts of Proxmox. Elsewhere the
/// same digits are something else: a time, or a part of the name of a disk.
const BEFORE_IDS: &[&str] = &[
    "VM ",
    "CT ",
    "vm ",
    "ct ",
    "VMID ",
    "vmid ",
    "guest ",
    "container ",
    "/vms/",
    "/lxc/",
    "/qemu/",
    "/qemu-server/",
];

/// An error of a node about `vmid`, with the name and the ID that the client knows.
pub fn text_to_api(node: &Node, vmid: Option<u32>, text: &str) -> String {
    translate(node, text, |id| vmid == Some(id))
}

/// A line of the log of a task. It can name every guest of the node, and other tasks.
pub fn log_to_api(node: &Node, text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("UPID:") {
        let (before, from) = rest.split_at(start);
        result.push_str(&translate(node, before, |_| true));
        let end = from.match_indices(':').nth(7).map(|(at, _)| at + 1);
        let upid = &from[..end.unwrap_or("UPID:".len())];
        match upid_to_api(node, upid) {
            Some(upid) => result.push_str(&upid),
            None => result.push_str(upid),
        }
        rest = &from[upid.len()..];
    }
    result + &translate(node, rest, |_| true)
}

fn translate(node: &Node, text: &str, wanted: impl Fn(u32) -> bool) -> String {
    let real = format!("nodes/{}/", node.pve_node);
    let text = text.replace(&real, &format!("nodes/{}/", node.name_in_api()));
    let mut result = String::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let (before, from) = rest.split_at(start);
        result.push_str(before);
        let end = from.find(|c: char| !c.is_ascii_digit());
        let (digits, after) = from.split_at(end.unwrap_or(from.len()));
        let id = digits.parse().ok().filter(|id| *id >= 100 && wanted(*id));
        let id = id.filter(|_| stands_before_id(&result));
        match id.and_then(|id| to_api(node.api_prefix, id)) {
            Some(id) => result.push_str(&id.to_string()),
            None => result.push_str(digits),
        }
        rest = after;
    }
    result + rest
}

/// Whether the text ends with one of the words, and not with a longer one such as "project".
fn stands_before_id(text: &str) -> bool {
    let text = text.trim_end_matches(['\'', '"']);
    BEFORE_IDS.iter().any(|word| {
        let before = text.strip_suffix(word);
        before.is_some_and(|before| {
            word.starts_with('/') || !before.ends_with(|c: char| c.is_alphanumeric())
        })
    })
}

/// Changes the node and the guest of a task ID:
/// `UPID:node:pid:start of the process:start:type:id:user:`.
fn rewrite(upid: &str, name: &str, guest: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut parts: Vec<&str> = upid.split(':').collect();
    if parts.len() != 9 || parts[0] != "UPID" {
        return None;
    }
    let (kind, id) = (parts[5], parts[6]);
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let of_guest = kind.starts_with("qm") || kind.starts_with("vz") || GUEST_TASKS.contains(&kind);
    let changed = match id.split_once('@') {
        None if of_guest && digits(id) => guest(id)?,
        Some((vmid, storage)) if VOLUME_TASKS.contains(&kind) && digits(vmid) => {
            format!("{}@{storage}", guest(vmid)?)
        }
        _ => id.to_owned(),
    };
    parts[1] = name;
    parts[6] = &changed;
    Some(parts.join(":"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Mode;

    fn node(id: i64, name: &str, prefix: u16) -> Node {
        Node {
            id,
            name: format!("Node {id}"),
            host: "192.0.2.10".into(),
            port: 8006,
            pve_node: name.into(),
            fingerprint: String::new(),
            token_id: "rookery@pve!panel".into(),
            mode: Mode::Always,
            mac: None,
            broadcast: None,
            hosts_panel: false,
            api_prefix: prefix,
            api_name: None,
        }
    }

    fn upid(node: &str, kind: &str, id: &str) -> String {
        format!("UPID:{node}:0000000A:00000001:6B49D200:{kind}:{id}:user@pve!panel:")
    }

    #[test]
    fn ids_get_the_prefix() {
        assert_eq!(to_api(2, 100), Some(2_000_100));
        assert_eq!(to_api(999, 999_999), Some(999_999_999));
        assert_eq!(to_api(1, 1_000_000), None);
        assert_eq!(to_api(1, 99), None);
    }

    #[test]
    fn only_the_id_of_the_node_is_read() {
        assert_eq!(to_real(2, "2000100"), Some(100));
        let wrong = [
            "100",
            "1000100",
            "02000100",
            "+2000100",
            " 2000100",
            "2000099",
            "99999999999",
            "",
            "2000100a",
        ];
        for id in wrong {
            assert_eq!(to_real(2, id), None, "{id}");
        }
    }

    #[test]
    fn task_ids_change_and_come_back() {
        let map = Map::new(vec![node(7, "node-b", 2)]);
        let node = map.node("node-b").unwrap();
        for (kind, id, seen) in [
            ("vzstart", "100", "2000100"),
            ("qmstop", "101", "2000101"),
            ("vncproxy", "102", "2000102"),
            ("imgdel", "103@local", "2000103@local"),
            ("srvreload", "networking", "networking"),
            ("cephcreatepool", "100", "100"),
            ("vzdump", "", ""),
            ("startall", "", ""),
        ] {
            let real = upid("node-b", kind, id);
            let shown = upid("node-b", kind, seen);
            assert_eq!(map.upid_to_api(node, &real).as_deref(), Some(&*shown));
            assert_eq!(map.upid_to_real(&shown), Some((7, real)));
        }
        let large = upid("node-b", "qmstart", "2000100");
        assert_eq!(map.upid_to_api(node, &large), None);
        for wrong in [
            upid("node-b", "vzstart", "100"),
            upid("node-b", "vzstart", "1000100"),
            upid("node-z", "vzstart", "2000100"),
            "UPID:node-b".to_owned(),
            String::new(),
        ] {
            assert_eq!(map.upid_to_real(&wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_double_name_is_served_once() {
        let mut nodes = vec![node(3, "pve", 2), node(1, "pve", 1)];
        let map = Map::new(nodes.clone());
        assert_eq!(map.node("pve").unwrap().id, 1);
        assert_eq!((map.name(1), map.name(3)), (Some("pve"), None));
        assert_eq!(map.served().count(), 1);

        nodes[0].api_name = Some("pve-two".into());
        let map = Map::new(nodes);
        assert_eq!(map.node("pve-two").unwrap().id, 3);
        assert_eq!(map.name(3), Some("pve-two"));
        let real = upid("pve", "vzstart", "100");
        let shown = map
            .upid_to_api(map.node("pve-two").unwrap(), &real)
            .unwrap();
        assert_eq!(shown, upid("pve-two", "vzstart", "2000100"));
        assert_eq!(map.upid_to_real(&shown), Some((3, real)));
    }
}
