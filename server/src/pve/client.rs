use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write;
use std::sync::Arc;
use std::time::Duration;

use hyper::ext::ReasonPhrase;
use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, RequestBuilder, Response, redirect};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::fingerprint::Pin;
use super::journal::{self, LogPage, LogQuery};
use super::packages::shorten_packages;
use super::types::{
    self, AgentAnswer, BridgeEntry, ClusterEntry, FeatureEntry, GuestEntry, InterfaceEntry,
    JournalRecord, LineEntry, LoginEntry, PendingEntry, SnapshotEntry, StorageEntry, TaskEntry,
    TaskStatusEntry, VersionEntry,
};
use super::{
    Bridge, Endpoint, Guest, GuestConfig, GuestId, GuestKind, GuestStatus, Holds, Interface, Level,
    LogEntry, Login, NodeNotes, NodeStatus, Official, Package, Permissions, PveError, Range,
    Sample, Snapshot, Storage, Task, TaskState, Token, Version, Volume,
};
use crate::secrets::Secret;
use crate::tasks::TaskFilter;

const TIMEOUT: Duration = Duration::from_secs(5);
/// A container gets its new disk before Proxmox answers.
const DISK_TIMEOUT: Duration = Duration::from_secs(600);
/// For answers that make the node read disks, databases or logs.
const SLOW_TIMEOUT: Duration = Duration::from_secs(30);
const LARGEST_ANSWER: usize = 16 * 1024 * 1024;

/// Proxmox wants it with a ticket, for every request that changes something.
const CSRF: HeaderName = HeaderName::from_static("csrfpreventiontoken");

/// Talks to one node. The certificate is checked before the token is sent.
#[derive(Clone)]
pub struct PveClient {
    http: Client,
    pin: Arc<Pin>,
    fingerprint: String,
    base: String,
    /// They say who is asking.
    credentials: HeaderMap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeCommand {
    Shutdown,
    Reboot,
}

/// What one task can do to many guests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Many {
    Start,
    Shutdown,
    Hibernate,
}

/// What nobody says is left to Proxmox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct How {
    pub force_stop: Option<bool>,
    pub timeout: Option<u32>,
    pub max_workers: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GuestCommand {
    Start,
    /// Asks the guest to turn off by itself.
    Shutdown,
    /// Turns it off at once.
    Stop,
    Reboot,
    /// As the button of a computer. This and the next ones are only for VMs.
    Reset,
    /// It stays in the RAM.
    Pause,
    Resume,
    /// Its RAM goes to the disk, and it turns off. A start takes it up again.
    Hibernate,
}

/// An answer for a client that knows Proxmox.
#[derive(Debug)]
pub struct Raw {
    pub status: u16,
    pub reason: String,
    pub body: Value,
}

/// The status for a request that did not even leave.
pub const NOT_CONNECTED: u16 = 595;

/// There was no answer. `status` is the one that Proxmox uses for that.
#[derive(Debug)]
pub struct RawError {
    pub status: u16,
    pub message: String,
}

impl RawError {
    fn new(status: u16, message: &str) -> RawError {
        RawError {
            status,
            message: message.to_owned(),
        }
    }
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

impl PveClient {
    pub fn new(endpoint: Endpoint, fingerprint: &str, token: Token) -> Result<PveClient, PveError> {
        let pin = Pin::new(Some(fingerprint));
        let value = format!("PVEAPIToken={}={}", token.id, token.secret);
        let mut authorization = HeaderValue::from_str(&value)
            .map_err(|_| PveError::Invalid("the token has characters it cannot have".into()))?;
        authorization.set_sensitive(true);
        Ok(PveClient {
            http: http_client(&pin)?,
            pin,
            fingerprint: fingerprint.to_owned(),
            base: format!("{}/api2/json", endpoint.url()),
            credentials: HeaderMap::from_iter([(AUTHORIZATION, authorization)]),
        })
    }

    /// Asks for a ticket. With `challenge`, the password is the answer to a second factor.
    /// The certificate is the saved one, or nothing is sent.
    pub async fn log_in(
        &self,
        user: &str,
        password: &str,
        challenge: Option<&Secret>,
    ) -> Result<Login, PveError> {
        let mut form = vec![("username", user), ("password", password)];
        form.extend(challenge.map(|ticket| ("tfa-challenge", ticket.as_str())));
        let path = "/access/ticket";
        let request = self.http.post(self.address(path)).form(&form);
        let response = self.exchange(request.timeout(SLOW_TIMEOUT)).await?;
        let entry: LoginEntry = read_data(path, response).await?;
        entry.try_into()
    }

    /// The same node, as the user who logged in.
    pub fn with_ticket(&self, login: &Login) -> Result<PveClient, PveError> {
        let header = |text: &str| {
            let mut value = HeaderValue::from_str(text)
                .map_err(|_| PveError::Invalid("the ticket has odd characters".into()))?;
            value.set_sensitive(true);
            Ok::<_, PveError>(value)
        };
        let cookie = header(&format!("PVEAuthCookie={}", login.ticket.as_str()))?;
        let csrf = header(login.csrf.as_str())?;
        Ok(PveClient {
            credentials: HeaderMap::from_iter([(COOKIE, cookie), (CSRF, csrf)]),
            ..self.clone()
        })
    }

    pub async fn version(&self) -> Result<Version, PveError> {
        self.get("/version").await
    }

    /// The name of the cluster the node belongs to, if any.
    pub async fn cluster_name(&self) -> Result<Option<String>, PveError> {
        let entries: Vec<ClusterEntry> = self.get("/cluster/status").await?;
        let cluster = entries.into_iter().find(|entry| entry.kind == "cluster");
        Ok(cluster.map(|entry| entry.name))
    }

    pub async fn node_name(&self) -> Result<String, PveError> {
        let entries: Vec<ClusterEntry> = self.get("/cluster/status").await?;
        entries
            .into_iter()
            .find(|entry| entry.kind == "node" && entry.local)
            .map(|entry| entry.name)
            // The name becomes part of the address of later calls.
            .filter(|name| crate::nodes::is_host_name(name))
            .ok_or_else(|| PveError::Invalid("the node does not say its name".to_owned()))
    }

    pub async fn permissions(&self) -> Result<Permissions, PveError> {
        self.get("/access/permissions").await
    }

    pub async fn node_status(&self, node: &str) -> Result<NodeStatus, PveError> {
        self.get(&format!("/nodes/{node}/status")).await
    }

    /// The running VMs and containers, sorted by ID.
    pub async fn running_guests(&self, node: &str) -> Result<Vec<Guest>, PveError> {
        let guests = self.guests(node).await?.into_iter();
        let running = guests.filter(|guest| guest.running && !guest.template);
        Ok(running
            .map(|guest| Guest {
                vmid: guest.vmid,
                name: guest.name,
                kind: guest.kind,
            })
            .collect())
    }

    /// The VMs and containers, sorted by ID. The ones that the token cannot see are left out.
    pub async fn guests(&self, node: &str) -> Result<Vec<GuestStatus>, PveError> {
        let mut guests = Vec::new();
        // Only the full list of the VMs says which ones are paused.
        for (path, kind) in [
            ("qemu?full=1", GuestKind::Vm),
            ("lxc", GuestKind::Container),
        ] {
            let entries: Vec<GuestEntry> = self.get_slow(&format!("/nodes/{node}/{path}")).await?;
            guests.extend(entries.into_iter().map(|entry| entry.into_status(kind)));
        }
        guests.sort_by_key(|guest| guest.vmid);
        Ok(guests)
    }

    /// Only the storages that can be used now.
    pub async fn storages(&self, node: &str) -> Result<Vec<Storage>, PveError> {
        let path = format!("/nodes/{node}/storage?enabled=1");
        let entries: Vec<StorageEntry> = self.get_slow(&path).await?;
        let mut storages: Vec<_> = entries
            .into_iter()
            .filter(|entry| entry.active)
            .map(|entry| entry.storage)
            .collect();
        storages.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(storages)
    }

    /// An ID that no guest has. With `wanted`, that one or an error.
    pub async fn free_id(&self, wanted: Option<u32>) -> Result<u32, PveError> {
        let query = wanted.map_or(String::new(), |id| format!("?vmid={id}"));
        let number: types::PerlNumber = self.get(&format!("/cluster/nextid{query}")).await?;
        Ok(number.0)
    }

    /// The files of a storage, sorted by name.
    pub async fn volumes(
        &self,
        node: &str,
        storage: &str,
        what: Holds,
    ) -> Result<Vec<Volume>, PveError> {
        check_storage_name(storage)?;
        let what = what.names()[0];
        let path = format!("/nodes/{node}/storage/{storage}/content?content={what}");
        let mut volumes: Vec<Volume> = self.get_slow(&path).await?;
        volumes.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(volumes)
    }

    /// The bridges that the token can use. The others are left out, with no error.
    pub async fn bridges(&self, node: &str) -> Result<Vec<Bridge>, PveError> {
        let path = format!("/nodes/{node}/network?type=any_bridge");
        let entries: Vec<BridgeEntry> = self.get_slow(&path).await?;
        let mut bridges: Vec<_> = entries.into_iter().map(Bridge::from).collect();
        bridges.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(bridges)
    }

    /// The templates that Proxmox offers for download.
    pub async fn official_templates(&self, node: &str) -> Result<Vec<Official>, PveError> {
        let path = format!("/nodes/{node}/aplinfo");
        let mut templates: Vec<Official> = self.get_slow(&path).await?;
        templates.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(templates)
    }

    pub async fn download_template(
        &self,
        node: &str,
        storage: &str,
        name: &str,
    ) -> Result<String, PveError> {
        let path = format!("/nodes/{node}/aplinfo");
        let form = [("storage", storage), ("template", name)];
        self.change(Method::POST, &path, &form).await
    }

    pub async fn create_guest(
        &self,
        node: &str,
        kind: GuestKind,
        options: &[(String, String)],
    ) -> Result<String, PveError> {
        let path = format!("/nodes/{node}/{}", kind_path(kind));
        self.change(Method::POST, &path, &pairs(options)).await
    }

    pub async fn clone_vm(
        &self,
        node: &str,
        template: u32,
        options: &[(String, String)],
    ) -> Result<String, PveError> {
        let path = format!("/nodes/{node}/qemu/{template}/clone");
        self.change(Method::POST, &path, &pairs(options)).await
    }

    /// `purge` also takes it out of the backup and replication jobs.
    pub async fn delete_guest(
        &self,
        node: &str,
        guest: GuestId,
        purge: bool,
    ) -> Result<String, PveError> {
        let purge = if purge { "?purge=1" } else { "" };
        let path = format!("{}{purge}", guest_path(node, guest));
        self.change(Method::DELETE, &path, &[]).await
    }

    pub async fn grow_disk(
        &self,
        node: &str,
        guest: GuestId,
        disk: &str,
        add_gib: u32,
        digest: &str,
    ) -> Result<String, PveError> {
        let path = format!("{}/resize", guest_path(node, guest));
        let size = format!("+{add_gib}G");
        let mut form = vec![("disk", disk), ("size", &size)];
        if !digest.is_empty() {
            form.push(("digest", digest));
        }
        self.change(Method::PUT, &path, &form).await
    }

    /// Changes options that can make Proxmox work for a while, such as a new disk. Answers
    /// with the task, if it has not already ended.
    pub async fn change_hardware(
        &self,
        node: &str,
        guest: GuestId,
        changes: &[(String, String)],
        digest: &str,
    ) -> Result<Option<String>, PveError> {
        let path = format!("{}/config", guest_path(node, guest));
        let mut form = pairs(changes);
        if !digest.is_empty() {
            form.push(("digest", digest));
        }
        // Only VMs have the call that makes a task.
        let (method, limit) = match guest.kind {
            GuestKind::Vm => (Method::POST, SLOW_TIMEOUT),
            GuestKind::Container => (Method::PUT, DISK_TIMEOUT),
        };
        self.change_within(method, &path, &form, limit).await
    }

    pub async fn notes(&self, node: &str) -> Result<NodeNotes, PveError> {
        self.get_slow(&format!("/nodes/{node}/config")).await
    }

    /// Only root can. Without a digest the node had no configuration.
    pub async fn save_notes(
        &self,
        node: &str,
        text: &str,
        digest: Option<&str>,
    ) -> Result<(), PveError> {
        let mut form = vec![match text {
            "" => ("delete", "description"),
            text => ("description", text),
        }];
        form.extend(digest.map(|digest| ("digest", digest)));
        let path = format!("/nodes/{node}/config");
        self.change::<Value>(Method::PUT, &path, &form).await?;
        Ok(())
    }

    pub async fn history(&self, node: &str, range: Range) -> Result<Vec<Sample>, PveError> {
        let range = range.as_str();
        self.get_slow(&format!(
            "/nodes/{node}/rrddata?timeframe={range}&cf=AVERAGE"
        ))
        .await
    }

    /// Running and finished tasks.
    pub async fn tasks(&self, node: &str, limit: u32) -> Result<Vec<Task>, PveError> {
        let path = format!("/nodes/{node}/tasks?source=all&limit={limit}");
        let entries: Vec<TaskEntry> = self.get(&path).await?;
        Ok(entries.into_iter().map(Task::from).collect())
    }

    /// At least the first `wanted` that the filter keeps, if there are.
    pub async fn tasks_with(
        &self,
        node: &str,
        filter: &TaskFilter,
        wanted: usize,
    ) -> Result<Vec<Task>, PveError> {
        let Some(query) = filter.query(wanted) else {
            return Ok(Vec::new());
        };
        // Only numbers and fixed words.
        let query = query.iter().map(|(name, value)| format!("{name}={value}"));
        let query = query.collect::<Vec<_>>().join("&");
        let path = format!("/nodes/{node}/tasks?{query}");
        let entries: Vec<TaskEntry> = self.get_slow(&path).await?;
        let mut tasks: Vec<_> = entries.into_iter().map(Task::from).collect();
        tasks.retain(|task| filter.keeps(task.ended.is_none(), &task.kind, &task.user));
        tasks.truncate(wanted);
        Ok(tasks)
    }

    /// A part of the whole list, from the newest.
    pub async fn task_list(
        &self,
        node: &str,
        vmid: Option<u32>,
        start: u32,
        limit: u32,
    ) -> Result<Vec<Task>, PveError> {
        let mut path = format!("/nodes/{node}/tasks?source=all&limit={limit}&start={start}");
        if let Some(vmid) = vmid {
            let _ = write!(path, "&vmid={vmid}");
        }
        let entries: Vec<TaskEntry> = self.get_slow(&path).await?;
        Ok(entries.into_iter().map(Task::from).collect())
    }

    /// `lines` counts only without a range.
    pub async fn log_page(
        &self,
        node: &str,
        query: &LogQuery,
        levels: bool,
        lines: u32,
    ) -> Result<LogPage, PveError> {
        let query = journal::address(query, levels, lines)?;
        let url = format!("{}/nodes/{node}/journal?{query}", self.base);
        let response = self.send(self.http.get(url).timeout(SLOW_TIMEOUT)).await?;
        journal::read(response, levels).await
    }

    /// When the node last downloaded the lists of packages, if it remembers it.
    pub async fn last_update_check(&self, node: &str) -> Result<Option<i64>, PveError> {
        let path = format!("/nodes/{node}/tasks?typefilter=aptupdate&statusfilter=ok&limit=1");
        let entries: Vec<TaskEntry> = self.get(&path).await?;
        Ok(entries.first().and_then(|entry| entry.endtime))
    }

    /// The latest messages. Nodes older than 9.2.4 need `level` to be `None`.
    pub async fn journal(
        &self,
        node: &str,
        level: Option<Level>,
        limit: u32,
    ) -> Result<Vec<LogEntry>, PveError> {
        let path = format!("/nodes/{node}/journal?lastentries={limit}");
        if let Some(level) = level {
            let path = format!("{path}&structured=1&priority={}", level.priority());
            let records: Vec<JournalRecord> = self.get_slow(&path).await?;
            return Ok(records
                .into_iter()
                .filter_map(JournalRecord::into_entry)
                .collect());
        }
        let lines: Vec<String> = self.get_slow(&path).await?;
        // The first and the last are positions in the journal, not messages.
        let messages = lines.len().saturating_sub(2);
        let lines = lines.into_iter().skip(1).take(messages);
        Ok(lines
            .map(|message| LogEntry {
                time: None,
                source: String::new(),
                message,
                level: None,
            })
            .collect())
    }

    /// From the list that the node downloaded by itself.
    pub async fn pending_updates(&self, node: &str) -> Result<Vec<Package>, PveError> {
        let mut list = self.get_slow(&format!("/nodes/{node}/apt/update")).await?;
        shorten_packages(&mut list);
        Ok(list)
    }

    /// The kernel that a reboot would start, if it is newer than the running one.
    pub async fn waiting_kernel(&self, node: &str) -> Result<Option<String>, PveError> {
        let path = format!("/nodes/{node}/apt/versions");
        let packages: Vec<VersionEntry> = self.get_slow(&path).await?;
        Ok(types::waiting_kernel(&packages))
    }

    pub async fn node_command(&self, node: &str, command: NodeCommand) -> Result<(), PveError> {
        let command = match command {
            NodeCommand::Shutdown => "shutdown",
            NodeCommand::Reboot => "reboot",
        };
        let url = format!("{}/nodes/{node}/status", self.base);
        let request = self.http.post(url).form(&[("command", command)]);
        self.send(request).await?;
        Ok(())
    }

    /// Answers with the ID of the Proxmox task that does it.
    pub async fn guest_command(
        &self,
        node: &str,
        guest: GuestId,
        command: GuestCommand,
    ) -> Result<String, PveError> {
        let (name, form): (_, &[_]) = match command {
            GuestCommand::Start => ("start", &[]),
            GuestCommand::Shutdown => ("shutdown", &[]),
            // Otherwise it waits for a shutdown that may never end.
            GuestCommand::Stop => ("stop", &[("overrule-shutdown", "1")]),
            GuestCommand::Reboot => ("reboot", &[]),
            GuestCommand::Reset => ("reset", &[]),
            GuestCommand::Pause => ("suspend", &[]),
            GuestCommand::Resume => ("resume", &[]),
            GuestCommand::Hibernate => ("suspend", &[("todisk", "1")]),
        };
        let path = format!("{}/status/{name}", guest_path(node, guest));
        self.change(Method::POST, &path, form).await
    }

    /// One task for all of them. With an empty list Proxmox would take every guest that it has.
    pub async fn many(&self, what: Many, guests: &[u32], how: How) -> Result<String, PveError> {
        assert!(!guests.is_empty(), "nobody is everybody");
        let (name, to_disk) = match what {
            Many::Start => ("start", None),
            Many::Shutdown => ("shutdown", None),
            Many::Hibernate => ("suspend", Some(1)),
        };
        let options = [
            ("to-disk", to_disk),
            ("force-stop", how.force_stop.map(u32::from)),
            ("timeout", how.timeout),
            ("max-workers", how.max_workers),
        ];
        let given = options.into_iter();
        let given = given.filter_map(|(name, value)| Some((name, value?)));
        let guests = guests.iter().map(|vmid| ("vms", *vmid));
        let form = guests.chain(given);
        let form: Vec<_> = form.map(|(name, n)| (name, n.to_string())).collect();
        let form: Vec<_> = form.iter().map(|(name, n)| (*name, n.as_str())).collect();
        let path = format!("/cluster/bulk-action/guest/{name}");
        self.change(Method::POST, &path, &form).await
    }

    pub async fn guest_config(&self, node: &str, guest: GuestId) -> Result<GuestConfig, PveError> {
        let path = format!("{}/config", guest_path(node, guest));
        let options: BTreeMap<String, Value> = self.get(&path).await?;
        Ok(types::into_config(options))
    }

    /// Without the changes that wait for a restart.
    pub async fn running_config(
        &self,
        node: &str,
        guest: GuestId,
    ) -> Result<GuestConfig, PveError> {
        let path = format!("{}/config?current=1", guest_path(node, guest));
        let options: BTreeMap<String, Value> = self.get(&path).await?;
        Ok(types::into_config(options))
    }

    /// Whether the node is turning off all its guests, for example because it shuts down.
    pub async fn is_stopping_all(&self, node: &str) -> Result<bool, PveError> {
        let path = format!("/nodes/{node}/tasks?source=active");
        let entries: Vec<TaskEntry> = self.get(&path).await?;
        let mut tasks = entries.into_iter().map(Task::from);
        Ok(tasks.any(|task| task.kind == "stopall" && task.ended.is_none()))
    }

    /// Proxmox refuses it when the configuration no longer has this digest.
    pub async fn save_guest_config(
        &self,
        node: &str,
        guest: GuestId,
        changes: &[(String, String)],
        delete: &[String],
        digest: &str,
    ) -> Result<(), PveError> {
        let path = format!("{}/config", guest_path(node, guest));
        let delete = delete.join(",");
        let mut form = pairs(changes);
        if !delete.is_empty() {
            form.push(("delete", &delete));
        }
        form.push(("digest", digest));
        self.change::<Value>(Method::PUT, &path, &form).await?;
        Ok(())
    }

    /// Forgets the new values of these options, which wait for a restart.
    pub async fn revert_guest_config(
        &self,
        node: &str,
        guest: GuestId,
        options: &[String],
        digest: &str,
    ) -> Result<(), PveError> {
        let path = format!("{}/config", guest_path(node, guest));
        let options = options.join(",");
        let form = [("revert", options.as_str()), ("digest", digest)];
        self.change::<Value>(Method::PUT, &path, &form).await?;
        Ok(())
    }

    /// The options whose new value waits for a restart of the guest.
    pub async fn pending(&self, node: &str, guest: GuestId) -> Result<Vec<String>, PveError> {
        let path = format!("{}/pending", guest_path(node, guest));
        let entries: Vec<PendingEntry> = self.get(&path).await?;
        let waiting = entries.into_iter().filter(PendingEntry::is_waiting);
        Ok(waiting.map(|entry| entry.key).collect())
    }

    /// The network cards seen from inside. A VM needs the guest agent.
    pub async fn interfaces(&self, node: &str, guest: GuestId) -> Result<Vec<Interface>, PveError> {
        let base = guest_path(node, guest);
        let entries: Option<Vec<InterfaceEntry>> = match guest.kind {
            GuestKind::Container => self.get_slow(&format!("{base}/interfaces")).await?,
            GuestKind::Vm => {
                let path = format!("{base}/agent/network-get-interfaces");
                self.get_slow::<AgentAnswer<_>>(&path).await?.result
            }
        };
        let entries = entries.unwrap_or_default().into_iter();
        Ok(entries.map(Interface::from).collect())
    }

    /// The newest first.
    pub async fn snapshots(&self, node: &str, guest: GuestId) -> Result<Vec<Snapshot>, PveError> {
        let path = format!("{}/snapshot", guest_path(node, guest));
        let entries: Vec<SnapshotEntry> = self.get_slow(&path).await?;
        let mut snapshots: Vec<_> = entries
            .into_iter()
            // It stands for the present state.
            .filter(|entry| entry.name != "current")
            .map(Snapshot::from)
            .collect();
        snapshots.sort_by_key(|snapshot| std::cmp::Reverse(snapshot.time));
        Ok(snapshots)
    }

    /// Whether the storage of the guest has snapshots.
    pub async fn can_snapshot(&self, node: &str, guest: GuestId) -> Result<bool, PveError> {
        let path = format!("{}/feature?feature=snapshot", guest_path(node, guest));
        let entry: FeatureEntry = self.get_slow(&path).await?;
        Ok(entry.has_feature)
    }

    pub async fn create_snapshot(
        &self,
        node: &str,
        guest: GuestId,
        name: &str,
        description: &str,
        memory: bool,
    ) -> Result<String, PveError> {
        check_snapshot_name(name)?;
        let path = format!("{}/snapshot", guest_path(node, guest));
        let mut form = vec![("snapname", name), ("description", description)];
        if memory {
            form.push(("vmstate", "1"));
        }
        self.change(Method::POST, &path, &form).await
    }

    pub async fn roll_back(
        &self,
        node: &str,
        guest: GuestId,
        name: &str,
        start: bool,
    ) -> Result<String, PveError> {
        check_snapshot_name(name)?;
        let path = format!("{}/snapshot/{name}/rollback", guest_path(node, guest));
        let start = if start { "1" } else { "0" };
        self.change(Method::POST, &path, &[("start", start)]).await
    }

    pub async fn delete_snapshot(
        &self,
        node: &str,
        guest: GuestId,
        name: &str,
    ) -> Result<String, PveError> {
        check_snapshot_name(name)?;
        let path = format!("{}/snapshot/{name}", guest_path(node, guest));
        self.change(Method::DELETE, &path, &[]).await
    }

    pub async fn task_state(&self, node: &str, upid: &str) -> Result<TaskState, PveError> {
        let upid = task_path(upid)?;
        let path = format!("/nodes/{node}/tasks/{upid}/status");
        Ok(self.get::<TaskStatusEntry>(&path).await?.into())
    }

    /// `limit` lines of what a task wrote, after the first `start`.
    pub async fn task_log(
        &self,
        node: &str,
        upid: &str,
        start: u32,
        limit: u32,
    ) -> Result<Vec<String>, PveError> {
        let upid = task_path(upid)?;
        let path = format!("/nodes/{node}/tasks/{upid}/log?start={start}&limit={limit}");
        let lines: Vec<LineEntry> = self.get_slow(&path).await?;
        // What Proxmox writes in place of an empty log.
        if start == 0 && lines.len() == 1 && lines[0].t == "no content" {
            return Ok(Vec::new());
        }
        Ok(lines.into_iter().map(|line| line.t).collect())
    }

    pub(super) fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Sends a call as it is and returns the answer as it is, errors included.
    pub async fn raw(
        &self,
        method: Method,
        path: &str,
        params: &[(String, String)],
    ) -> Result<Raw, RawError> {
        let query = method == Method::GET || method == Method::DELETE;
        let request = self.http.request(method, format!("{}{path}", self.base));
        let request = request.timeout(SLOW_TIMEOUT);
        let request = match query {
            true if params.is_empty() => request,
            true => request.query(params),
            false => request.form(params),
        };
        let request = request.headers(self.credentials.clone());
        // Proxmox uses the same two numbers for a node of the cluster that does not answer.
        let failed = |error: reqwest::Error| {
            let status = if error.is_connect() {
                NOT_CONNECTED
            } else {
                596
            };
            match self.pin.refused() {
                Some(_) => RawError::new(596, "certificate verify failed"),
                None if error.is_timeout() => RawError::new(status, "Connection timed out"),
                None if status == NOT_CONNECTED => RawError::new(status, "No route to host"),
                None => RawError::new(status, "Connection reset by peer"),
            }
        };
        let mut response = request.send().await.map_err(failed)?;
        let status = response.status();
        let reason = reason(&response);
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > LARGEST_ANSWER {
                return Err(RawError::new(597, "the answer is too large"));
            }
        }
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if status.is_success() && !body.is_object() {
            return Err(RawError::new(597, "Garbled response"));
        }
        Ok(Raw {
            status: status.as_u16(),
            reason,
            body,
        })
    }

    pub(super) fn credentials(&self) -> HeaderMap {
        self.credentials.clone()
    }

    pub(super) fn address(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub(super) async fn ask<T: DeserializeOwned>(
        &self,
        path: &str,
        form: &[(&str, &str)],
    ) -> Result<T, PveError> {
        self.change(Method::POST, path, form).await
    }

    async fn change<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        form: &[(&str, &str)],
    ) -> Result<T, PveError> {
        self.change_within(method, path, form, SLOW_TIMEOUT).await
    }

    async fn change_within<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        form: &[(&str, &str)],
        limit: Duration,
    ) -> Result<T, PveError> {
        let request = self.http.request(method, format!("{}{path}", self.base));
        match self.send(request.timeout(limit).form(form)).await {
            // Proxmox lost its own worker, which may still be doing it. 595 is not here: then
            // the worker never got the request.
            Err(PveError::Api {
                status: 596 | 597 | 599,
                message,
            }) => Err(PveError::Unreachable(message)),
            answer => read_data(path, answer?).await,
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, PveError> {
        self.get_within(path, TIMEOUT).await
    }

    pub(super) async fn get_slow<T: DeserializeOwned>(&self, path: &str) -> Result<T, PveError> {
        self.get_within(path, SLOW_TIMEOUT).await
    }

    async fn get_within<T: DeserializeOwned>(
        &self,
        path: &str,
        limit: Duration,
    ) -> Result<T, PveError> {
        let request = self.http.get(format!("{}{path}", self.base));
        let response = self.send(request.timeout(limit)).await?;
        read_data(path, response).await
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, PveError> {
        self.exchange(request.headers(self.credentials.clone()))
            .await
    }

    async fn exchange(&self, request: RequestBuilder) -> Result<Response, PveError> {
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                return Err(match self.pin.refused() {
                    Some(found) => PveError::FingerprintMismatch { found },
                    None => PveError::Unreachable(describe(&error)),
                });
            }
        };
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let message = error_message(response).await;
        Err(match status.as_u16() {
            401 => PveError::Unauthorized,
            403 => PveError::Forbidden(message),
            status => PveError::Api { status, message },
        })
    }
}

async fn read_data<T: DeserializeOwned>(path: &str, mut response: Response) -> Result<T, PveError> {
    let lost = |error: reqwest::Error| PveError::Unreachable(describe(&error));
    let mut text = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(lost)? {
        text.extend_from_slice(&chunk);
        if text.len() > LARGEST_ANSWER {
            return Err(PveError::Invalid(format!(
                "{path}: the answer is too large"
            )));
        }
    }
    let envelope: Envelope<T> = serde_json::from_slice(&text)
        .map_err(|error| PveError::Invalid(format!("{path}: {error}")))?;
    Ok(envelope.data)
}

pub(crate) fn guest_path(node: &str, guest: GuestId) -> String {
    format!("/nodes/{node}/{}/{}", kind_path(guest.kind), guest.vmid)
}

fn kind_path(kind: GuestKind) -> &'static str {
    match kind {
        GuestKind::Vm => "qemu",
        GuestKind::Container => "lxc",
    }
}

fn pairs(options: &[(String, String)]) -> Vec<(&str, &str)> {
    let options = options.iter();
    options
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// The names that Proxmox accepts, which are also safe inside an address and an option.
pub fn is_storage_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(plain)
}

fn check_storage_name(name: &str) -> Result<(), PveError> {
    if is_storage_name(name) {
        Ok(())
    } else {
        Err(PveError::Invalid("this storage name is not valid".into()))
    }
}

/// The names that Proxmox accepts, without "current", which it uses for the present state.
pub fn is_snapshot_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    (2..=40).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(plain)
        && name != "current"
}

fn check_snapshot_name(name: &str) -> Result<(), PveError> {
    if is_snapshot_name(name) {
        Ok(())
    } else {
        Err(PveError::Invalid("this snapshot name is not valid".into()))
    }
}

/// The ID of a task, safe inside an address.
pub(crate) fn task_path(upid: &str) -> Result<String, PveError> {
    let refused = |c: char| matches!(c, '/' | '\\' | '?' | '#' | '%') || !c.is_ascii_graphic();
    if !upid.starts_with("UPID:") || upid.len() > 300 || upid.contains(refused) {
        return Err(PveError::Invalid("this task ID is not valid".into()));
    }
    let mut path = String::new();
    for c in upid.chars() {
        if c.is_ascii_alphanumeric() || ":@!._-".contains(c) {
            path.push(c);
        } else {
            let _ = write!(path, "%{:02X}", c as u32);
        }
    }
    Ok(path)
}

fn reason(response: &Response) -> String {
    let reason = response.extensions().get::<ReasonPhrase>();
    reason
        .map(|reason| String::from_utf8_lossy(reason.as_bytes()).into_owned())
        .or_else(|| response.status().canonical_reason().map(str::to_owned))
        .unwrap_or_default()
}

/// Proxmox puts the reason in the status line, and details about parameters in the body.
async fn error_message(response: Response) -> String {
    let reason = reason(&response);
    let body: Value = match response.bytes().await {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Value::Null,
    };
    let details: Vec<_> = body["errors"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, text)| format!("{name}: {}", text.as_str().unwrap_or_default().trim()))
        .collect();
    if details.is_empty() {
        reason
    } else {
        format!("{reason} {}", details.join(", "))
    }
}

pub(super) fn http_client(pin: &Arc<Pin>) -> Result<Client, PveError> {
    Client::builder()
        .tls_backend_preconfigured(pin.tls_config()?)
        .https_only(true)
        .no_proxy()
        .redirect(redirect::Policy::none())
        .timeout(TIMEOUT)
        .connect_timeout(TIMEOUT)
        // Shorter than the time between polls: a node that restarted has forgotten
        // the old connections, and each one would look like a failure.
        .pool_idle_timeout(Duration::from_secs(4))
        .build()
        .map_err(|error| PveError::Invalid(describe(&error)))
}

/// The most precise cause of a network error, without the address.
pub(super) fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "no answer in time".to_owned();
    }
    let mut cause: &dyn Error = error;
    while let Some(source) = cause.source() {
        cause = source;
    }
    cause.to_string()
}
