//! What is known about every guest, and what the user decided about it.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, Notify, Semaphore, watch};

use crate::db::Db;
use crate::guest_settings::listed_name;
use crate::guests::{
    AddressProblem, GuestMode, GuestView, Label, Link, Network, NodeGuests, READINGS_BEFORE_ALARM,
    born, can_have_agent, is_replaced, is_same_guest, networks, next_state,
};
use crate::pve::{GuestConfig, GuestId, GuestKind, GuestStatus, Interface};
use crate::secrets::random;

/// Guests turn on one after the other after their node.
const BOOT_SECONDS: u64 = 300;
/// A guest that has just started may need a moment to get an address.
const QUICK_TRIES: u8 = 6;
/// Each reading of the addresses starts a process on the node.
const READERS: usize = 2;

#[derive(Debug, thiserror::Error)]
#[error("This guest no longer exists")]
pub struct GuestNotFound;

#[derive(Clone)]
pub struct Guests {
    db: Db,
    books: Arc<Mutex<HashMap<i64, Book>>>,
    changes: watch::Sender<u64>,
}

/// The guests of one node.
struct Book {
    /// Grows at every change.
    number: u64,
    online: bool,
    /// The node has been on for long enough to have started its guests.
    settled: bool,
    at: Option<i64>,
    entries: BTreeMap<u32, Entry>,
    saved_at: Option<Instant>,
    /// Held while a list is read, so that an old answer never replaces a new one.
    reading: Arc<AsyncMutex<()>>,
    readers: Arc<Semaphore>,
    /// Told when the node has come on, and when its first list after that is there.
    returned: Arc<Notify>,
    listed: Arc<Notify>,
    /// The choices of guests whose last reading, from another version, cannot be read.
    without_reading: HashMap<u32, Choices>,
}

#[derive(Clone)]
struct Entry {
    choices: Choices,
    last: Last,
    stopped_readings: u32,
    /// When to read the addresses. `None` is now.
    next_addresses: Option<Instant>,
    tries: u8,
    unsaved: bool,
}

#[derive(Clone)]
struct Choices {
    mode: GuestMode,
    stopped_by_user: bool,
    /// Also "no" is a choice, against what the agent found.
    chosen: BTreeMap<Label, bool>,
    links: Vec<Link>,
    /// Another one for each new guest, also with the ID and the name of an old one.
    /// 0 is no identity: no permission can be for this guest.
    identity: i64,
}

impl Default for Choices {
    fn default() -> Choices {
        Choices {
            mode: GuestMode::default(),
            stopped_by_user: false,
            chosen: BTreeMap::new(),
            links: Vec::new(),
            identity: new_identity(),
        }
    }
}

fn new_identity() -> i64 {
    random().map_or(0, |bytes| i64::from_le_bytes(bytes) & i64::MAX | 1)
}

#[derive(Clone, Serialize, Deserialize)]
struct Last {
    at: i64,
    /// It was in the last list.
    present: bool,
    /// The last name that surely belonged to this guest and not to another with its ID.
    known_as: String,
    status: GuestStatus,
    networks: Vec<Network>,
    address_problem: Option<AddressProblem>,
    /// When Proxmox made it, if it says so.
    #[serde(default)]
    born: Option<String>,
    /// The system inside, as the configuration says it.
    #[serde(default)]
    system: Option<String>,
    /// The services that the agent found.
    #[serde(default)]
    found: Vec<Label>,
}

impl Entry {
    /// Permissions end when another guest took the place of this one. What the
    /// administrator chose stays, because a restored guest is one of these too.
    fn recognise(&mut self, config: &GuestConfig) {
        let last = &mut self.last;
        if is_replaced(last.born.as_deref(), &last.networks, config) {
            self.choices.identity = new_identity();
            last.found = Vec::new();
            last.networks = networks(config, None, &[], last.at);
            self.next_addresses = None;
            self.unsaved = true;
        }
        let born = born(config);
        self.unsaved |= last.born != born;
        last.born = born;
        let system = config.values.get("ostype").cloned();
        self.unsaved |= last.system != system;
        last.system = system;
    }

    fn new(status: GuestStatus, at: i64) -> Entry {
        Entry {
            choices: Choices::default(),
            last: Last {
                at,
                present: true,
                known_as: status.name.clone(),
                status,
                networks: Vec::new(),
                address_problem: None,
                born: None,
                system: None,
                found: Vec::new(),
            },
            stopped_readings: 0,
            next_addresses: None,
            tries: 0,
            unsaved: true,
        }
    }

    fn identity(&self) -> Option<i64> {
        let sure = self.last.present && self.last.known_as == self.last.status.name;
        Some(self.choices.identity).filter(|identity| sure && *identity != 0)
    }

    fn view(&self, online: bool) -> GuestView {
        let status = self.last.status.clone();
        let mode = if status.template {
            GuestMode::OnDemand
        } else {
            self.choices.mode
        };
        let stopped = self.choices.stopped_by_user;
        let known = self
            .last
            .networks
            .iter()
            .any(|one| !one.addresses.is_empty());
        GuestView {
            state: next_state(online, status.running, mode, stopped, self.stopped_readings),
            identity: self.identity().map_or(String::new(), |one| one.to_string()),
            can_have_agent: can_have_agent(&status, self.last.system.as_deref()),
            status,
            mode,
            labels: [Label::Dns, Label::Dhcp]
                .into_iter()
                .filter(|label| {
                    let chosen = self.choices.chosen.get(label).copied();
                    chosen.unwrap_or_else(|| self.last.found.contains(label))
                })
                .collect(),
            chosen: self.choices.chosen.clone(),
            found: self.last.found.clone(),
            links: self.choices.links.clone(),
            networks: self.last.networks.clone(),
            address_problem: self.last.address_problem.filter(|_| !known),
        }
    }

    /// Takes over a new reading of the same guest.
    fn update(&mut self, status: GuestStatus, at: i64, settled: bool) {
        let old = &self.last.status;
        if status.running && (!old.running || status.uptime < old.uptime) {
            self.next_addresses = None;
            self.tries = 0;
        }
        if status.running {
            self.stopped_readings = 0;
        } else if settled && status.lock.is_none() {
            // A lock means that Proxmox stopped it for a while, for example for a backup.
            self.stopped_readings = self.stopped_readings.saturating_add(1);
        }
        let stopped = self.choices.stopped_by_user && !status.running;
        // Load and uptime change at every reading. They are saved with the rest, now and then.
        self.unsaved |= !self.last.present
            || stopped != self.choices.stopped_by_user
            || (old.running, &old.name, old.template)
                != (status.running, &status.name, status.template);
        self.choices.stopped_by_user = stopped;
        self.last.present = true;
        self.last.at = at;
        self.last.status = status;
    }
}

impl Guests {
    pub fn new(db: Db) -> Guests {
        Guests {
            db,
            books: Arc::default(),
            changes: watch::Sender::new(0),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// The number of the last change of each node.
    pub fn numbers(&self) -> Vec<(i64, u64)> {
        let books = lock(&self.books);
        let mut numbers: Vec<_> = books.iter().map(|(id, book)| (*id, book.number)).collect();
        numbers.sort_unstable();
        numbers
    }

    pub fn of_node(&self, node_id: i64) -> Option<NodeGuests> {
        let books = lock(&self.books);
        let book = books.get(&node_id)?;
        let present = book.entries.values().filter(|entry| entry.last.present);
        Some(NodeGuests {
            node_id,
            at: book.at,
            guests: present.map(|entry| entry.view(book.online)).collect(),
        })
    }

    pub fn snapshot(&self) -> Vec<NodeGuests> {
        let numbers = self.numbers().into_iter();
        numbers.filter_map(|(id, _)| self.of_node(id)).collect()
    }

    pub fn get(&self, node_id: i64, vmid: u32) -> Result<GuestView, GuestNotFound> {
        let books = lock(&self.books);
        let book = books.get(&node_id).ok_or(GuestNotFound)?;
        let entry = book.entries.get(&vmid).filter(|entry| entry.last.present);
        Ok(entry.ok_or(GuestNotFound)?.view(book.online))
    }

    /// What tells this guest from others that had or will have its ID. There is none while
    /// a guest has a new name and nobody has looked yet if it is still the same one.
    pub fn identity(&self, node_id: i64, vmid: u32) -> Option<i64> {
        let books = lock(&self.books);
        let entry = books.get(&node_id)?.entries.get(&vmid)?;
        entry.identity()
    }

    /// Takes the guests of a node from the database.
    pub async fn load(&self, node_id: i64) -> Result<()> {
        let rows = self.db.call(move |connection| {
            let sql = "SELECT vmid, mode, stopped_by_user, labels, links, last, identity
                       FROM guests WHERE node_id = ?1";
            let mut statement = connection.prepare(sql)?;
            let rows = statement.query_map([node_id], |row| {
                let text = |index| row.get::<_, String>(index);
                Ok((
                    row.get::<_, u32>(0)?,
                    text(1)?,
                    row.get(2)?,
                    text(3)?,
                    text(4)?,
                    text(5)?,
                    row.get(6)?,
                ))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        });
        let mut entries = BTreeMap::new();
        let mut without_reading = HashMap::new();
        for (vmid, mode, stopped_by_user, labels, links, last, identity) in rows.await? {
            let mode = if mode == "always" {
                GuestMode::Always
            } else {
                GuestMode::OnDemand
            };
            let choices = Choices {
                mode,
                stopped_by_user,
                chosen: read_labels(&labels),
                links: serde_json::from_str(&links).unwrap_or_default(),
                identity,
            };
            // Another version may have written it in another way. The next list brings it back.
            let Ok(last) = serde_json::from_str::<Last>(&last) else {
                without_reading.insert(vmid, choices);
                continue;
            };
            let entry = Entry {
                choices,
                last,
                stopped_readings: 0,
                next_addresses: None,
                tries: 0,
                unsaved: false,
            };
            entries.insert(vmid, entry);
        }
        let book = Book {
            number: 0,
            online: false,
            settled: false,
            at: entries.values().map(|entry| entry.last.at).max(),
            entries,
            saved_at: None,
            reading: Arc::default(),
            readers: Arc::new(Semaphore::new(READERS)),
            returned: Arc::default(),
            listed: Arc::default(),
            without_reading,
        };
        lock(&self.books).insert(node_id, book);
        self.tell();
        Ok(())
    }

    pub fn remove(&self, node_id: i64) {
        lock(&self.books).remove(&node_id);
        self.tell();
    }

    /// The node has another address and may be another one. What the user decided stays for
    /// the guests that are found again.
    pub fn hide_all(&self, node_id: i64) {
        self.change(node_id, |book| {
            book.at = None;
            for entry in book.entries.values_mut() {
                entry.last.present = false;
                entry.unsaved = true;
            }
        });
    }

    /// Says whether the node was off for this and is now on.
    pub fn set_node(&self, node_id: i64, online: bool, uptime: u64) -> bool {
        let mut books = lock(&self.books);
        let Some(book) = books.get_mut(&node_id) else {
            return false;
        };
        book.settled = online && uptime >= BOOT_SECONDS;
        if book.online == online {
            return false;
        }
        book.online = online;
        for entry in book.entries.values_mut() {
            entry.stopped_readings = 0;
        }
        book.number += 1;
        drop(books);
        self.tell();
        online
    }

    pub(crate) fn returned(&self, node_id: i64) -> Option<Arc<Notify>> {
        Some(lock(&self.books).get(&node_id)?.returned.clone())
    }

    pub(crate) fn listed(&self, node_id: i64) -> Option<Arc<Notify>> {
        Some(lock(&self.books).get(&node_id)?.listed.clone())
    }

    pub(crate) fn reading_lock(&self, node_id: i64) -> Option<Arc<AsyncMutex<()>>> {
        Some(lock(&self.books).get(&node_id)?.reading.clone())
    }

    pub(crate) fn readers(&self, node_id: i64) -> Option<Arc<Semaphore>> {
        Some(lock(&self.books).get(&node_id)?.readers.clone())
    }

    /// The guests of a list that could be new ones with an old ID.
    pub(crate) fn doubtful(&self, node_id: i64, list: &[GuestStatus]) -> Vec<GuestStatus> {
        let books = lock(&self.books);
        let Some(book) = books.get(&node_id) else {
            return Vec::new();
        };
        let mut found = list.to_vec();
        found.retain(|status| {
            let entry = book.entries.get(&status.vmid);
            entry.is_some_and(|entry| {
                entry.last.status.kind == status.kind && entry.last.known_as != status.name
            })
        });
        found
    }

    /// Whether this list brings a guest that should be on closer to its alarm.
    pub(crate) fn near_alarm(&self, node_id: i64, list: &[GuestStatus]) -> bool {
        let books = lock(&self.books);
        let Some(book) = books.get(&node_id).filter(|book| book.settled) else {
            return false;
        };
        list.iter().filter(|status| !status.running).any(|status| {
            let entry = book.entries.get(&status.vmid);
            entry.is_some_and(|entry| {
                entry.choices.mode == GuestMode::Always
                    && !entry.choices.stopped_by_user
                    && entry.stopped_readings < READINGS_BEFORE_ALARM
            })
        })
    }

    /// Takes over a complete list. The guests that are off count for an alarm only with
    /// `counts`. `configs` has the doubtful guests that could be read.
    pub(crate) fn set_list(
        &self,
        node_id: i64,
        list: Vec<GuestStatus>,
        configs: &HashMap<u32, GuestConfig>,
        counts: bool,
        now: i64,
    ) {
        self.change(node_id, |book| {
            for (vmid, entry) in &mut book.entries {
                if entry.last.present && !list.iter().any(|status| status.vmid == *vmid) {
                    entry.last.present = false;
                    // It was deleted, and what comes back later may be another one.
                    entry.choices.identity = new_identity();
                    entry.unsaved = true;
                }
            }
            for status in list {
                let config = configs.get(&status.vmid);
                let Some(entry) = book.entries.get_mut(&status.vmid) else {
                    let choices = book.without_reading.remove(&status.vmid);
                    let mut entry = Entry::new(status, now);
                    entry.choices = choices.unwrap_or_default();
                    book.entries.insert(entry.last.status.vmid, entry);
                    continue;
                };
                let last = &entry.last;
                let old = (last.status.kind, last.known_as.as_str(), &*last.networks);
                let nothing = GuestConfig::default();
                let new = (
                    status.kind,
                    status.name.as_str(),
                    config.unwrap_or(&nothing),
                );
                let same = is_same_guest(old, new);
                if last.status.kind != status.kind || (config.is_some() && !same) {
                    *entry = Entry::new(status, now);
                    continue;
                }
                if same && entry.last.known_as != status.name {
                    entry.last.known_as = status.name.clone();
                    entry.unsaved = true;
                }
                if let Some(config) = config {
                    entry.recognise(config);
                }
                entry.update(status, now, book.settled && counts);
            }
            book.at = Some(now);
        });
    }

    /// The guests whose addresses are to be read now. They are not named again for `period`.
    pub(crate) fn take_due(&self, node_id: i64, period: Duration) -> Vec<GuestStatus> {
        let mut books = lock(&self.books);
        let Some(book) = books.get_mut(&node_id) else {
            return Vec::new();
        };
        let now = Instant::now();
        let mut due = Vec::new();
        for entry in book.entries.values_mut() {
            if entry.last.present && entry.next_addresses.is_none_or(|at| at <= now) {
                entry.next_addresses = Some(now + period);
                due.push(entry.last.status.clone());
            }
        }
        due
    }

    /// Compares the guest with its configuration of this moment, before a permission that is
    /// for it alone is used. The list can be some seconds old.
    pub(crate) fn confirm(&self, node_id: i64, guest: GuestId, config: &GuestConfig) {
        self.change(node_id, |book| {
            let Some(entry) = book.entries.get_mut(&guest.vmid) else {
                return;
            };
            let last = &entry.last;
            let old = (last.status.kind, last.known_as.as_str(), &*last.networks);
            let name = listed_name(guest, config);
            if is_same_guest(old, (guest.kind, &name, config)) {
                entry.recognise(config);
            } else {
                // The next list makes room for the new one.
                entry.choices.identity = new_identity();
                entry.unsaved = true;
            }
        });
    }

    /// `live` is what was seen from inside the guest, or why nobody could look.
    pub(crate) fn set_networks(
        &self,
        node_id: i64,
        guest: &GuestStatus,
        config: &GuestConfig,
        live: Result<Vec<Interface>, AddressProblem>,
        now: i64,
        retry: Duration,
    ) {
        self.change(node_id, |book| {
            let Some(entry) = book.entries.get_mut(&guest.vmid) else {
                return;
            };
            // A new guest can take the ID between the list and this. With its cards here, the
            // next list would take it for the old one.
            let last = &entry.last;
            let old = (last.status.kind, last.known_as.as_str(), &*last.networks);
            let name = listed_name(guest.id(), config);
            if !is_same_guest(old, (guest.kind, &name, config)) {
                return;
            }
            entry.recognise(config);
            let problem = live.as_ref().err().copied();
            let problem = problem.unwrap_or(AddressProblem::NeverSeen);
            let live = live.ok();
            let found = networks(config, live.as_deref(), &entry.last.networks, now);
            let fresh = |network: &Network| {
                let mut addresses = network.addresses.iter();
                !network.inside && addresses.any(|address| address.seen == Some(now))
            };
            let may_come = matches!(
                problem,
                AddressProblem::NeverSeen | AddressProblem::AgentSilent
            );
            if guest.running && may_come && entry.tries < QUICK_TRIES && !found.iter().any(fresh) {
                entry.tries += 1;
                entry.next_addresses = Some(Instant::now() + retry);
            }
            let last = &mut entry.last;
            let known = |networks: &[Network]| -> Vec<_> {
                let cards = networks.iter();
                cards
                    .map(|card| {
                        let ips = card.addresses.iter().map(|one| (one.ip, one.fixed));
                        (card.mac.clone(), ips.collect::<Vec<_>>())
                    })
                    .collect()
            };
            entry.unsaved |= known(&last.networks) != known(&found);
            last.networks = found;
            last.address_problem = Some(problem);
        });
    }

    pub async fn choose(
        &self,
        node_id: i64,
        vmid: u32,
        mode: GuestMode,
        chosen: BTreeMap<Label, bool>,
    ) -> Result<GuestView> {
        self.decide(node_id, vmid, |choices| {
            choices.mode = mode;
            choices.chosen = chosen;
        })
        .await
    }

    /// What the agent of this guest found.
    pub(crate) fn set_found(&self, node_id: i64, vmid: u32, found: Vec<Label>) {
        self.change(node_id, |book| {
            if let Some(entry) = book.entries.get_mut(&vmid) {
                entry.unsaved |= entry.last.found != found;
                entry.last.found = found;
            }
        });
    }

    /// Remembers that the user stopped it. A list asked for before that must not undo it.
    pub(crate) async fn mark_stopped(&self, node_id: i64, vmid: u32) {
        let Some(reading) = self.reading_lock(node_id) else {
            return;
        };
        let _reading = reading.lock().await;
        let marked = self.decide(node_id, vmid, |choices| choices.stopped_by_user = true);
        if let Err(error) = marked.await {
            tracing::error!("guest {vmid}: cannot save that it was stopped: {error:#}");
        }
    }

    /// Forgets a guest that Rookery deleted, with everything that the user decided about it.
    /// A list asked for before that must not bring it back.
    pub(crate) async fn mark_deleted(&self, node_id: i64, vmid: u32) {
        let Some(reading) = self.reading_lock(node_id) else {
            return;
        };
        let _reading = reading.lock().await;
        self.change(node_id, |book| {
            book.entries.remove(&vmid);
        });
        let forget = self.db.call(move |connection| {
            let sql = "DELETE FROM guests WHERE node_id = ?1 AND vmid = ?2";
            connection.execute(sql, params![node_id, vmid])?;
            Ok(())
        });
        if let Err(error) = forget.await {
            tracing::error!("guest {vmid}: cannot forget it: {error:#}");
        }
    }

    /// Saves before it tells the pages, so they never see what a restart would lose.
    pub async fn set_links(&self, node_id: i64, vmid: u32, links: Vec<Link>) -> Result<GuestView> {
        self.decide(node_id, vmid, |choices| choices.links = links)
            .await
    }

    async fn decide(
        &self,
        node_id: i64,
        vmid: u32,
        change: impl FnOnce(&mut Choices),
    ) -> Result<GuestView> {
        {
            let mut books = lock(&self.books);
            let book = books.get_mut(&node_id).ok_or(GuestNotFound)?;
            let entry = book.entries.get_mut(&vmid);
            let entry = entry.filter(|entry| entry.last.present);
            let entry = entry.ok_or(GuestNotFound)?;
            change(&mut entry.choices);
            entry.unsaved = true;
        }
        self.save(node_id).await?;
        self.change(node_id, |_| {});
        Ok(self.get(node_id, vmid)?)
    }

    /// Writes what is news, and everything when `every` has passed or the node is off.
    pub(crate) async fn save_if_due(&self, node_id: i64, every: Duration) {
        let due = {
            let mut books = lock(&self.books);
            let Some(book) = books.get_mut(&node_id) else {
                return;
            };
            let due = match book.saved_at {
                Some(at) => at.elapsed() >= every || !book.online,
                None => book.online && book.at.is_some(),
            };
            if due {
                book.saved_at = book.online.then(Instant::now);
                book.entries
                    .values_mut()
                    .for_each(|entry| entry.unsaved = true);
            }
            due || book.entries.values().any(|entry| entry.unsaved)
        };
        if due && let Err(error) = self.save(node_id).await {
            tracing::error!("server {node_id}: cannot save its guests: {error:#}");
        }
    }

    pub(crate) async fn save(&self, node_id: i64) -> Result<()> {
        let books = self.books.clone();
        // The rows are taken with the database in hand, so an older copy never comes later.
        let write = move |connection: &mut rusqlite::Connection| {
            let rows: Vec<_> = {
                let mut books = lock(&books);
                let Some(book) = books.get_mut(&node_id) else {
                    return Ok(());
                };
                let entries = book.entries.iter_mut().filter(|(_, entry)| entry.unsaved);
                entries
                    .map(|(vmid, entry)| {
                        entry.unsaved = false;
                        (*vmid, entry.clone())
                    })
                    .collect()
            };
            let written = write_rows(connection, node_id, &rows);
            if written.is_err()
                && let Some(book) = lock(&books).get_mut(&node_id)
            {
                for (vmid, _) in &rows {
                    if let Some(entry) = book.entries.get_mut(vmid) {
                        entry.unsaved = true;
                    }
                }
            }
            written
        };
        self.db.call(write).await
    }

    fn change(&self, node_id: i64, change: impl FnOnce(&mut Book)) {
        let mut books = lock(&self.books);
        let Some(book) = books.get_mut(&node_id) else {
            return;
        };
        change(book);
        book.number += 1;
        drop(books);
        self.tell();
    }

    fn tell(&self) {
        self.changes.send_modify(|count| *count += 1);
    }
}

/// Until version 0.6 there was only a list of those that were chosen.
fn read_labels(text: &str) -> BTreeMap<Label, bool> {
    let old = serde_json::from_str::<Vec<Label>>(text);
    let old = old.map(|labels| labels.into_iter().map(|label| (label, true)).collect());
    old.or_else(|_| serde_json::from_str(text))
        .unwrap_or_default()
}

fn write_rows(
    connection: &mut rusqlite::Connection,
    node_id: i64,
    rows: &[(u32, Entry)],
) -> Result<()> {
    let transaction = connection.transaction()?;
    for (vmid, entry) in rows {
        let choices = &entry.choices;
        let mode = match choices.mode {
            GuestMode::Always => "always",
            GuestMode::OnDemand => "on_demand",
        };
        transaction.execute(
            "INSERT INTO guests (node_id, vmid, mode, stopped_by_user, labels, links, last,
                                 identity)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (node_id, vmid) DO UPDATE SET mode = excluded.mode,
               stopped_by_user = excluded.stopped_by_user, labels = excluded.labels,
               links = excluded.links, last = excluded.last, identity = excluded.identity",
            params![
                node_id,
                vmid,
                mode,
                choices.stopped_by_user,
                serde_json::to_string(&choices.chosen)?,
                serde_json::to_string(&choices.links)?,
                serde_json::to_string(&entry.last)?,
                choices.identity,
            ],
        )?;
    }
    transaction.commit()?;
    Ok(())
}

/// Whether the addresses of this guest can only come from its agent.
pub(crate) fn needs_agent(guest: &GuestStatus) -> bool {
    guest.kind == GuestKind::Vm
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
