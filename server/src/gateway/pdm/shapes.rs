//! From the results of the core to the answers of PDM.

use super::super::core::user_of;
use crate::tasks::{self, TaskFilter, When};
use futures_util::future::join_all;
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use serde_json::{Map as Object, Value, json};

use super::super::answer::Answer;
use super::super::core::{Ask, Fault};
use super::super::{Privilege, Target};
use super::routes::Shape;
use super::search::{Entry, Search};
use super::types;
use super::{Found, folder_of};
use crate::nodes::Node;

/// How often PDM looks at a task that it waits for.
const EACH_LOOK: Duration = Duration::from_secs(1);
const OFF: &str = "the node does not answer";

/// The history has names of its own. Those of the nodes and of the guests are not the same.
const HISTORY: &[(&str, &str)] = &[
    ("time", "time"),
    ("uptime", "uptime"),
    ("cpu", "cpu-current"),
    ("maxcpu", "cpu-max"),
    ("iowait", "cpu-iowait"),
    ("loadavg", "cpu-avg1"),
    ("mem", "mem-used"),
    ("memused", "mem-used"),
    ("maxmem", "mem-total"),
    ("memtotal", "mem-total"),
    ("swapused", "swap-used"),
    ("swaptotal", "swap-total"),
    ("disk", "disk-used"),
    ("rootused", "disk-used"),
    ("maxdisk", "disk-total"),
    ("roottotal", "disk-total"),
    ("diskread", "disk-read"),
    ("diskwrite", "disk-write"),
    ("netin", "net-in"),
    ("netout", "net-out"),
];

/// The privileges of PDM on a guest, each with all those of Proxmox VE that it stands for.
const OF_GUEST: &[(&str, &[Privilege])] = &[
    ("Resource.Audit", &[Privilege::VmAudit]),
    ("Resource.PowerManagement", &[Privilege::VmPowerMgmt]),
    (
        "Resource.Manage",
        &[Privilege::VmSnapshot, Privilege::VmPowerMgmt],
    ),
    (
        "Resource.Modify",
        &[
            Privilege::VmConfigCpu,
            Privilege::VmConfigMemory,
            Privilege::VmConfigNetwork,
            Privilege::VmConfigOptions,
        ],
    ),
];
const OF_NODE: &[(&str, &[Privilege])] = &[
    ("Resource.Audit", &[Privilege::SysAudit]),
    ("Sys.PowerManagement", &[Privilege::SysPowerMgmt]),
];
/// Everything in a remote.
const OF_REMOTE: &[(&str, &[Privilege])] = &[(
    "Resource.Audit",
    &[
        Privilege::VmAudit,
        Privilege::SysAudit,
        Privilege::DatastoreAudit,
    ],
)];

/// What Rookery says of itself. It follows this version of PDM.
pub fn own(shape: Shape) -> Value {
    match shape {
        Shape::Ping => json!("pong"),
        Shape::Version => json!({ "version": "1.2", "release": "2", "repoid": "rookery" }),
        _ => Value::Null,
    }
}

impl Found {
    pub(super) async fn show(
        &self,
        ask: &Ask<'_>,
        ours: &HashMap<String, String>,
    ) -> Result<Answer, Fault> {
        Ok(match self.route.shape {
            Shape::Ping | Shape::Version => Answer::data(own(self.route.shape)),
            Shape::Permissions => Answer::data(self.permissions(ask)),
            Shape::Remotes => {
                let seen = |node: &&Node| ask.may(Privilege::SysAudit, Target::Node(node.id));
                let folder = ours.get("folder").map(String::as_str);
                let Some(nodes) = self.in_folder(ask, folder) else {
                    return Ok(no_folder(folder));
                };
                let nodes = nodes.into_iter().filter(seen);
                Answer::data(nodes.map(remote).collect())
            }
            Shape::Folders => {
                let nodes = self.nodes.iter().filter(|node| ask.reaches(Some(node)));
                let folders: BTreeSet<_> = nodes.filter_map(folder_of).collect();
                let folders = folders.into_iter();
                let folders =
                    folders.map(|folder| json!({ "folder": folder, "ancestor-only": false }));
                Answer::data(folders.collect())
            }
            Shape::Remote => Answer::data(remote(self.node.as_ref().ok_or(Fault::NoNode)?)),
            Shape::RemoteNames => {
                let nodes = self.nodes.iter().filter(|node| ask.reaches(Some(node)));
                let names = nodes.map(|node| json!({ "remote": node.name_in_api() }));
                Answer::data(names.collect())
            }
            Shape::AllResources => self.all_resources(ask, ours).await?,
            Shape::AllTasks => self.all_tasks(ask, ours).await?,
            Shape::Top => self.top(ask, ours).await?,
            Shape::Resources => self.resources(ask, ours).await?,
            Shape::Nodes => self.cast(json!({ "data": self.each(ask).await? })),
            Shape::Updates => Answer::data(match &self.node {
                Some(node) => updates(ask, node),
                None => {
                    let seen = |node: &&Node| ask.may(Privilege::SysAudit, Target::Node(node.id));
                    let nodes = self.nodes.iter().filter(seen);
                    let all = nodes.map(|node| (node.name_in_api().to_owned(), updates(ask, node)));
                    json!({ "remotes": all.collect::<Object<_, _>>() })
                }
            }),
            Shape::Same => self.cast(ask.one().await?),
            Shape::Untouched => Answer::body(ask.one().await?),
            Shape::History => self.cast(history(&ask.one().await?["data"])),
            Shape::TaskStatus => loop {
                let body = ask.one().await?;
                let wait = ours.get("wait").is_some_and(|wait| wait == "1");
                if !wait || body["data"]["status"] != "running" {
                    break self.cast(body);
                }
                tokio::time::sleep(EACH_LOOK).await;
            },
            Shape::Started => {
                let body = ask.one().await?;
                let Some(upid) = body["data"].as_str() else {
                    return Ok(Answer::plain(
                        400,
                        "the node did not send the ID of its task",
                    ));
                };
                let mut answer = Answer::data(json!(format!("pve:{}!{upid}", self.remote())));
                answer.upid = Some(upid.to_owned());
                answer
            }
            Shape::Done => {
                ask.one().await?;
                Answer::data(Value::Null)
            }
        })
    }

    /// The whole body of a node, with the types of the description.
    fn cast(&self, mut body: Value) -> Answer {
        match types::cast(&mut body["data"], &self.described.returns) {
            Ok(()) => Answer::body(body),
            Err(text) => Answer::plain(400, &text),
        }
    }

    /// What the one node of this address says of itself.
    async fn each(&self, ask: &Ask<'_>) -> Result<Vec<Value>, Fault> {
        let answers = ask.each(&self.node).await;
        let entries = answers.into_iter().next().and_then(|(_, data)| data);
        entries.ok_or(Fault::Off)
    }

    async fn resources(
        &self,
        ask: &Ask<'_>,
        ours: &HashMap<String, String>,
    ) -> Result<Answer, Fault> {
        let kinds: &[&str] = match ours.get("kind").map(String::as_str) {
            None => &["qemu", "lxc", "node", "storage"],
            Some("vm") => &["qemu", "lxc"],
            Some("node") => &["node"],
            Some("storage") => &["storage"],
            Some("sdn") => &[],
            Some(_) => return Err(not_in_list("kind")),
        };
        let node = self.node.as_ref().ok_or(Fault::NoNode)?;
        let mut list = resources(ask, node, self.each(ask).await?);
        list.retain(|entry| kinds.iter().any(|kind| entry["type"] == *kind));
        Ok(Answer::data(json!(list)))
    }

    /// The nodes of the asked folder. Nobody learns of one that the token does not reach.
    fn in_folder(&self, ask: &Ask<'_>, folder: Option<&str>) -> Option<Vec<&Node>> {
        let Some(wanted) = folder else {
            return Some(self.nodes.iter().collect());
        };
        let of_it = |node: &&Node| folder_of(node) == Some(wanted) && ask.reaches(Some(node));
        let nodes: Vec<_> = self.nodes.iter().filter(of_it).collect();
        (!nodes.is_empty()).then_some(nodes)
    }

    async fn all_resources(
        &self,
        ask: &Ask<'_>,
        ours: &HashMap<String, String>,
    ) -> Result<Answer, Fault> {
        let wanted = ours.get("resource-type").map(String::as_str);
        let known = ["storage", "qemu", "lxc", "network", "datastore", "node"];
        if wanted.is_some_and(|wanted| !known.contains(&wanted)) {
            return Err(not_in_list("resource-type"));
        }
        let mut search = Search::read(ours.get("search").map_or("", String::as_str));
        if !search.take("view").is_empty() {
            return Err(Fault::wrong("search", "Rookery has no views of PDM"));
        }
        let mut folders = search.take("folder");
        let only_here = folders.len() == usize::from(!folders.is_empty());
        if !only_here || (!folders.is_empty() && ours.contains_key("folder")) {
            return Err(Fault::wrong("search", "a search can select one folder"));
        }
        folders.extend(ours.get("folder").cloned());
        let folder = folders.first().map(String::as_str);
        let Some(nodes) = self.in_folder(ask, folder) else {
            return Ok(no_folder(folder));
        };
        let nodes = nodes.into_iter().filter(|node| ask.reaches(Some(node)));
        let mut remotes = Vec::new();
        for (node, entries) in ask.each(nodes).await {
            let name = node.name_in_api();
            let Some(entries) = entries else {
                if search.can_match(name) {
                    remotes.push(json!({ "remote": name, "error": OFF }));
                }
                continue;
            };
            let found = |resource: Option<&Value>| {
                let entry = Entry {
                    remote: name,
                    resource,
                };
                search.matches(&entry)
            };
            let mut list = resources(ask, node, entries);
            list.retain(|entry| wanted.is_none_or(|wanted| entry["type"] == wanted));
            list.retain(|entry| found(Some(entry)));
            if list.is_empty() && !found(None) {
                continue;
            }
            for entry in &mut list {
                let kind = entry["type"].as_str().unwrap_or_default();
                entry["type"] = json!(format!("pve-{kind}"));
            }
            remotes.push(json!({ "remote": name, "resources": list }));
        }
        Ok(Answer::data(json!(remotes)))
    }

    async fn all_tasks(
        &self,
        ask: &Ask<'_>,
        ours: &HashMap<String, String>,
    ) -> Result<Answer, Fault> {
        let (filter, start, limit) = task_filter(ours)?;
        let folder = ours.get("folder").map(String::as_str);
        let Some(nodes) = self.in_folder(ask, folder) else {
            return Ok(no_folder(folder));
        };
        let mut nodes: Vec<_> = nodes.into_iter().filter(|n| ask.reaches(Some(n))).collect();
        if let Some(remote) = ours.get("remote") {
            // The same words for a remote that the token does not reach.
            let all = self.nodes.iter().filter(|node| ask.reaches(Some(node)));
            if !all.into_iter().any(|node| node.name_in_api() == remote) {
                return Ok(Answer::plain(404, &format!("no such remote '{remote}'")));
            }
            nodes.retain(|node| node.name_in_api() == remote);
        }
        if let Some(name) = ours.get("node") {
            nodes.retain(|node| node.pve_node == *name);
        }
        let asked = nodes.iter().map(async |node| {
            let tasks = ask.tasks_of(node, &filter, start + limit).await;
            Some((node.id, tasks?))
        });
        let lists = join_all(asked).await.into_iter().flatten().collect();
        let seconds = |value: &Value| {
            let text = value.as_str().and_then(|text| text.parse().ok());
            value.as_i64().or(text)
        };
        let when = |task: &Value| When {
            started: seconds(&task["starttime"]).unwrap_or_default(),
            ended: seconds(&task["endtime"]),
        };
        let page = tasks::join(lists, when, start, limit).into_iter();
        let page = page.filter_map(|(id, mut task)| {
            let node = nodes.iter().find(|node| node.id == id)?;
            let upid = task["upid"].as_str()?.to_owned();
            task["user"] = json!(user_of(&upid));
            task["upid"] = json!(format!("pve:{}!{upid}", node.name_in_api()));
            task["worker_type"] = task["type"].take();
            task["worker_id"] = task["id"].take();
            let task = task.as_object_mut()?;
            if !task.contains_key("endtime") {
                task.remove("status");
            }
            Some(json!(task))
        });
        Ok(self.cast(json!({ "data": page.collect::<Vec<_>>() })))
    }

    /// Only what holds for the whole place. A privilege for a part of it is not here.
    fn permissions(&self, ask: &Ask<'_>) -> Value {
        let mut answer = Object::new();
        let mut add = |path: String, target: Target, all: &[(&str, &[Privilege])]| {
            let held = all.iter().filter(|(_, needed)| {
                let mut needed = needed.iter();
                needed.all(|one| ask.may(*one, target))
            });
            let held: Object<_, _> = held
                .map(|(name, _)| (name.to_string(), json!(true)))
                .collect();
            if !held.is_empty() {
                answer.insert(path, Value::Object(held));
            }
        };
        for node in &self.nodes {
            let base = format!("/resource/{}", node.name_in_api());
            let whole = Target::Node(node.id);
            add(base.clone(), whole, OF_REMOTE);
            add(format!("{base}/node/{}", node.pve_node), whole, OF_NODE);
            for guest in ask.known(node) {
                let target = Target::Guest(node.id, guest.vmid);
                add(format!("{base}/guest/{}", guest.vmid), target, OF_GUEST);
            }
        }
        Value::Object(answer)
    }
}

/// How many updates wait on a node. Nothing is asked to it, as in PDM. The state of its
/// repositories is left out, because Rookery does not read them.
fn updates(ask: &Ask<'_>, node: &Node) -> Value {
    if ask.is_off(node) {
        return json!({
            "remote-type": "pve", "status": "error", "status-message": OFF, "nodes": {},
        });
    }
    let Some(known) = ask.updates(node) else {
        return json!({ "remote-type": "pve", "status": "unknown", "nodes": {} });
    };
    // A list that only root can read is as old as the last time it was read so.
    let read_at = if known.list_needs_root {
        known.listed_at
    } else {
        Some(known.read_at)
    };
    let summary = match read_at {
        Some(at) => json!({
            "number-of-updates": known.packages.len(), "last-refresh": at, "status": "success",
        }),
        None => json!({
            "number-of-updates": 0, "last-refresh": 0, "status": "error",
            "status-message": "this node lists its updates only to root",
        }),
    };
    json!({ "remote-type": "pve", "status": "success", "nodes": { &node.pve_node: summary } })
}

/// What is asked, and the page of it.
fn task_filter(ours: &HashMap<String, String>) -> Result<(TaskFilter, usize, usize), Fault> {
    let number = |name: &str| ours.get(name).and_then(|value| value.parse::<i64>().ok());
    let size = |name: &str, usual: i64| {
        let value = number(name).unwrap_or(usual);
        usize::try_from(value).map_err(|_| Fault::wrong(name, "value must have a minimum of 0"))
    };
    let is_set = |name: &str| ours.get(name).is_some_and(|value| value == "1");
    let (start, limit) = (size("start", 0)?, size("limit", 50)?);
    // 0 is everything, and that is as far as the list goes.
    let limit = match limit {
        0 => tasks::DEEPEST.saturating_sub(start),
        limit => limit,
    };
    if start.saturating_add(limit) > tasks::DEEPEST {
        let text = format!("the list has only the newest {} tasks", tasks::DEEPEST);
        return Err(Fault::wrong("start", &text));
    }
    let vmid = match number("vmid").map(u32::try_from) {
        None => None,
        Some(Ok(vmid)) if vmid > 0 => Some(vmid),
        Some(_) => return Err(Fault::wrong("vmid", "value must have a minimum of 1")),
    };
    if vmid.is_some() && !ours.contains_key("remote") {
        return Err(Fault::wrong("vmid", "a guest ID needs a remote"));
    }
    let status = ours.get("statusfilter").map_or("", String::as_str);
    let status: Vec<_> = status.split(',').filter(|one| !one.is_empty()).collect();
    if !status
        .iter()
        .all(|one| ["ok", "warning", "error", "unknown"].contains(one))
    {
        return Err(not_in_list("statusfilter"));
    }
    let filter = TaskFilter {
        vmid,
        errors: is_set("errors"),
        running: is_set("running"),
        since: number("since"),
        until: number("until"),
        kind: ours.get("typefilter").cloned(),
        user: ours.get("userfilter").cloned(),
        status: status.into_iter().map(str::to_owned).collect(),
    };
    Ok((filter, start, limit))
}

pub(super) fn not_in_list(name: &str) -> Fault {
    Fault::wrong(name, "value is not defined in the enumeration.")
}

/// A node as a remote. PDM never shows the secret, and leaves its place empty.
fn no_folder(name: Option<&str>) -> Answer {
    let name = name.unwrap_or_default();
    Answer::plain(404, &format!("no such folder '{name}'"))
}

fn remote(node: &Node) -> Value {
    let host = if node.host.contains(':') && !node.host.starts_with('[') {
        format!("[{}]", node.host)
    } else {
        node.host.clone()
    };
    let address = format!(
        "hostname={host}:{},fingerprint={}",
        node.port, node.fingerprint
    );
    let mut remote = json!({
        "id": node.name_in_api(), "type": "pve", "nodes": [address], "authid": node.token_id,
        "token": "",
    });
    if let Some(folder) = folder_of(node) {
        remote["folder"] = json!(folder);
    }
    remote
}

fn history(points: &Value) -> Value {
    let points = points.as_array().into_iter().flatten().map(|point| {
        let named = HISTORY.iter().filter_map(|(name, new)| {
            let value = point.get(*name)?;
            Some(((*new).to_owned(), value.clone()))
        });
        Value::Object(named.collect())
    });
    json!({ "data": points.collect::<Vec<_>>() })
}

pub(super) fn resources(ask: &Ask<'_>, node: &Node, entries: Vec<Value>) -> Vec<Value> {
    let entries = entries.into_iter();
    // Without the privilege its numbers are missing, and PDM has no place to say so.
    let seen = |entry: &Value| {
        entry["type"] != "node" || ask.may(Privilege::SysAudit, Target::Node(node.id))
    };
    let shown = entries.filter(seen);
    shown
        .filter_map(|entry| resource(node.name_in_api(), &entry))
        .collect()
}

/// Proxmox VE leaves out what is empty. PDM fills in the same zeros and empty texts.
fn resource(remote: &str, entry: &Value) -> Option<Value> {
    let text = |name: &str| json!(entry[name].as_str().unwrap_or_default());
    let int = |name: &str| types::to_int(&entry[name]).map_or(json!(0), Value::Number);
    let number = |name: &str| match &entry[name] {
        Value::Number(number) => json!(number),
        _ => json!(0),
    };
    let yes = |name: &str| json!(types::to_bool(&entry[name]).unwrap_or_default());
    let base = format!("remote/{remote}");
    let node = entry["node"].as_str().unwrap_or_default();
    let kind = entry["type"].as_str()?;
    let mut new = match kind {
        "qemu" | "lxc" => {
            let vmid = types::to_int(&entry["vmid"])?;
            json!({
                "id": format!("{base}/guest/{vmid}"), "vmid": vmid, "node": node,
                "name": text("name"), "pool": text("pool"), "status": text("status"),
                "template": yes("template"), "uptime": int("uptime"),
                "cpu": number("cpu"), "maxcpu": number("maxcpu"),
                "mem": int("mem"), "maxmem": int("maxmem"),
                "disk": int("disk"), "maxdisk": int("maxdisk"),
            })
        }
        "node" => json!({
            "id": format!("{base}/node/{node}"), "node": node, "status": text("status"),
            "level": text("level"), "uptime": int("uptime"), "cgroup-mode": int("cgroup-mode"),
            "cpu": number("cpu"), "maxcpu": number("maxcpu"),
            "mem": int("mem"), "maxmem": int("maxmem"),
        }),
        "storage" => {
            let storage = entry["storage"].as_str().unwrap_or_default();
            json!({
                "id": format!("{base}/storage/{node}/{storage}"), "storage": storage,
                "node": node, "status": text("status"), "shared": yes("shared"),
                "disk": int("disk"), "maxdisk": int("maxdisk"),
            })
        }
        _ => return None,
    };
    new["type"] = json!(kind);
    if kind != "storage"
        && let Some(state) = entry["hastate"].as_str()
    {
        new["ha-state"] = json!(state);
    }
    if kind == "qemu" || kind == "lxc" {
        if let Some(lock) = entry["lock"].as_str() {
            new["lock"] = json!(lock);
        }
        let tags = entry["tags"].as_str().unwrap_or_default();
        let tags = tags.split([';', ',', ' ']).filter(|tag| !tag.is_empty());
        let tags: Vec<_> = tags.collect();
        if !tags.is_empty() {
            new["tags"] = json!(tags);
        }
    }
    Some(new)
}
