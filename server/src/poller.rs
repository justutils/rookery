//! Asks every node how it is, and tells the open pages when something changes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use anyhow::Result;
use serde::Serialize;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, watch};
use tokio::task::AbortHandle;
use tokio::time::MissedTickBehavior;

use crate::clock::Clock;
use crate::config::Timing;
use crate::guest_store::Guests;
use crate::nodes::{Node, NodeStore};
use crate::pve::{Missing, NodeStatus, PveClient, PveError, missing_privileges};
use crate::readings::Readings;
use crate::state::{Event, NodeState, Problem, Saved, View};
use crate::updates::NodeUpdates;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeView {
    pub node: Node,
    pub view: View,
    pub last_seen: Option<i64>,
    pub uptime: Option<u64>,
    pub pve_version: Option<String>,
    pub missing_privileges: Vec<Missing>,
}

/// The last readings of a node, with a number that grows at every change.
pub type Numbered = (i64, u64, Option<Arc<Readings>>);

#[derive(Clone)]
pub struct Poller {
    shared: Arc<Shared>,
}

struct Shared {
    store: NodeStore,
    guests: Guests,
    clock: Arc<dyn Clock>,
    timing: Timing,
    watched: Mutex<HashMap<i64, Watched>>,
    /// What the pages see. A node leaves it when it is removed.
    views: Mutex<HashMap<i64, NodeView>>,
    changes: watch::Sender<u64>,
    readings: Mutex<HashMap<i64, Numbered>>,
    readings_changes: watch::Sender<u64>,
    updates: Mutex<HashMap<i64, Arc<NodeUpdates>>>,
    updates_changes: watch::Sender<u64>,
}

struct Watched {
    current: Arc<AsyncMutex<Current>>,
    tasks: Tasks,
}

/// The poll, the slower readings, the guests and their addresses.
struct Tasks([AbortHandle; 4]);

impl Tasks {
    fn abort(&self) {
        self.0.iter().for_each(AbortHandle::abort);
    }
}

struct Current {
    node: Node,
    state: NodeState,
    saved: Saved,
    last_seen: Option<i64>,
    status: Option<NodeStatus>,
    missing: Vec<Missing>,
    readings: Option<Readings>,
    /// The database does not have the current readings.
    unsaved: bool,
    last_save: Option<Instant>,
    /// Grows every time the node turns from any other state to online.
    returns: u64,
    removed: bool,
}

impl Current {
    fn is_online(&self) -> bool {
        matches!(self.state.view(), View::Online { .. })
    }

    fn view(&self) -> NodeView {
        let status = self.status.as_ref();
        NodeView {
            node: self.node.clone(),
            view: self.state.view(),
            last_seen: self.last_seen,
            uptime: status.map(|status| status.uptime),
            pve_version: status.and_then(NodeStatus::version),
            missing_privileges: self.missing.clone(),
        }
    }
}

impl Poller {
    pub fn new(store: NodeStore, guests: Guests, clock: Arc<dyn Clock>, timing: Timing) -> Poller {
        Poller {
            shared: Arc::new(Shared {
                store,
                guests,
                clock,
                timing,
                watched: Mutex::default(),
                views: Mutex::default(),
                changes: watch::Sender::new(0),
                readings: Mutex::default(),
                readings_changes: watch::Sender::new(0),
                updates: Mutex::default(),
                updates_changes: watch::Sender::new(0),
            }),
        }
    }

    pub async fn start(&self) -> Result<()> {
        for node in self.shared.store.list().await? {
            self.reload(node.id).await?;
        }
        Ok(())
    }

    pub fn stop(&self) {
        for (_, watched) in lock(&self.shared.watched).drain() {
            watched.tasks.abort();
        }
    }

    /// Takes over the saved configuration after a node was added or edited, and polls it now.
    pub async fn reload(&self, id: i64) -> Result<()> {
        // An answer from the old address must not count for the new one.
        if let Some(watched) = lock(&self.shared.watched).get(&id) {
            watched.tasks.abort();
        }
        // Saving one node can change another: only one of them hosts Rookery.
        for node in self.shared.store.list().await? {
            let known = lock(&self.shared.watched)
                .get(&node.id)
                .map(|watched| watched.current.clone());
            match known {
                Some(current) => {
                    let mut current = current.lock().await;
                    if current.node != node {
                        self.configure(&mut current, node).await;
                    }
                }
                None if node.id == id => self.watch(node).await?,
                None => {}
            }
        }
        if let Some(watched) = lock(&self.shared.watched).get_mut(&id) {
            watched.tasks.abort();
            watched.tasks = self.spawn(id, &watched.current);
        }
        Ok(())
    }

    async fn configure(&self, current: &mut Current, node: Node) {
        let moved = (&current.node.host, current.node.port) != (&node.host, node.port);
        let mode = node.mode;
        current.node = node;
        if moved {
            current.state = NodeState::restore(mode, Saved::default());
            current.last_seen = None;
            current.status = None;
            current.missing = Vec::new();
            current.readings = None;
            self.save_readings(current).await;
            self.publish_readings(current);
            self.shared.guests.hide_all(current.node.id);
            self.set_updates(current, None).await;
        }
        self.apply(current, Event::ModeChanged(mode)).await;
    }

    async fn watch(&self, node: Node) -> Result<()> {
        let id = node.id;
        let saved = self.shared.store.saved_state(id).await?;
        let current = Current {
            state: NodeState::restore(node.mode, saved),
            node,
            saved,
            last_seen: None,
            status: None,
            missing: Vec::new(),
            readings: self.shared.store.saved_readings(id).await?,
            unsaved: false,
            last_save: None,
            returns: 0,
            removed: false,
        };
        self.shared.guests.load(id).await?;
        self.publish(&current);
        self.publish_readings(&current);
        if let Some(updates) = self.shared.store.saved_updates(id).await? {
            self.publish_updates(id, Some(updates));
        }
        let current = Arc::new(AsyncMutex::new(current));
        let tasks = self.spawn(id, &current);
        if let Some(old) = lock(&self.shared.watched).insert(id, Watched { current, tasks }) {
            old.tasks.abort();
        }
        Ok(())
    }

    /// Forgets a node. An answer that is still on its way is dropped.
    pub async fn remove(&self, id: i64) {
        let Some(watched) = lock(&self.shared.watched).remove(&id) else {
            return;
        };
        watched.tasks.abort();
        watched.current.lock().await.removed = true;
        lock(&self.shared.views).remove(&id);
        lock(&self.shared.readings).remove(&id);
        self.shared.guests.remove(id);
        self.publish_updates(id, None);
        self.shared.changes.send_modify(|count| *count += 1);
    }

    /// Every node, sorted by name.
    pub fn snapshot(&self) -> Vec<NodeView> {
        let mut views: Vec<_> = lock(&self.shared.views).values().cloned().collect();
        views.sort_by_key(|view| (view.node.name.to_lowercase(), view.node.id));
        views
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.shared.changes.subscribe()
    }

    pub fn readings(&self) -> Vec<Numbered> {
        lock(&self.shared.readings).values().cloned().collect()
    }

    pub fn subscribe_readings(&self) -> watch::Receiver<u64> {
        self.shared.readings_changes.subscribe()
    }

    /// The pending updates of every node that ever told them.
    pub fn updates(&self) -> Vec<Arc<NodeUpdates>> {
        let mut updates: Vec<_> = lock(&self.shared.updates).values().cloned().collect();
        updates.sort_by_key(|updates| updates.node_id);
        updates
    }

    pub fn subscribe_updates(&self) -> watch::Receiver<u64> {
        self.shared.updates_changes.subscribe()
    }

    /// Takes a list that was not read by the poller.
    pub(crate) async fn record_updates(&self, updates: NodeUpdates) {
        let id = updates.node_id;
        let current = lock(&self.shared.watched)
            .get(&id)
            .map(|watched| watched.current.clone());
        if let Some(current) = current {
            self.set_updates(&*current.lock().await, Some(updates))
                .await;
        }
    }

    /// Forgets a list that only root can read again.
    pub(crate) fn forget_list(&self, id: i64) {
        if let Some(updates) = lock(&self.shared.updates).get_mut(&id)
            && updates.list_needs_root
        {
            let updates = Arc::make_mut(updates);
            updates.listed_at = None;
            updates.packages = Vec::new();
        }
    }

    /// When the node last started, if it was seen since.
    pub(crate) fn booted_at(&self, id: i64) -> Option<i64> {
        let views = lock(&self.shared.views);
        let view = views.get(&id)?;
        Some(view.last_seen? - i64::try_from(view.uptime?).ok()?)
    }

    pub(crate) fn updates_of(&self, id: i64) -> Option<Arc<NodeUpdates>> {
        lock(&self.shared.updates).get(&id).cloned()
    }

    /// Makes the pages look again at what the nodes do with their updates.
    pub(crate) fn touch_updates(&self) {
        self.shared.updates_changes.send_modify(|count| *count += 1);
    }

    /// Holds a node still: until the result is dropped, nothing else changes its state.
    pub async fn act(&self, id: i64) -> Option<Acting> {
        let current = lock(&self.shared.watched).get(&id)?.current.clone();
        let current = current.lock_owned().await;
        (!current.removed).then(|| Acting {
            poller: self.clone(),
            current,
        })
    }

    fn spawn(&self, id: i64, current: &Arc<AsyncMutex<Current>>) -> Tasks {
        let poll = self.clone().poll(id, current.clone());
        let read = self.clone().read(id, current.clone());
        Tasks([
            tokio::spawn(poll).abort_handle(),
            tokio::spawn(read).abort_handle(),
            tokio::spawn(self.clone().read_guests_forever(id)).abort_handle(),
            tokio::spawn(self.clone().read_addresses_forever(id)).abort_handle(),
        ])
    }

    async fn poll(self, id: i64, current: Arc<AsyncMutex<Current>>) {
        let mut ticks = tokio::time::interval(self.shared.timing.poll);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut client = None;
        loop {
            ticks.tick().await;
            if client.is_none() {
                client = self.client(id).await;
            }
            let Some(client) = &client else { continue };
            let name = current.lock().await.node.pve_node.clone();
            let answer = client.node_status(&name).await;
            self.record(&mut *current.lock().await, answer).await;
        }
    }

    /// Reads what can be slow, apart from the poll, so it never delays the status.
    async fn read(self, id: i64, current: Arc<AsyncMutex<Current>>) {
        let mut ticks = tokio::time::interval(self.shared.timing.poll);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut client = None;
        let mut last: Option<(Instant, u64)> = None;
        let mut last_updates: Option<(Instant, u64)> = None;
        loop {
            ticks.tick().await;
            let (name, returns, slow) = {
                let current = current.lock().await;
                let Some(readings) = current.readings.as_ref().filter(|_| current.is_online())
                else {
                    continue;
                };
                let name = current.node.pve_node.clone();
                (name, current.returns, readings.slow.clone())
            };
            let due = last.is_none_or(|(at, seen)| {
                at.elapsed() >= self.shared.timing.slow || seen != returns
            });
            if !due {
                continue;
            }
            if client.is_none() {
                client = self.client(id).await;
            }
            let Some(client) = &client else { continue };
            last = Some((Instant::now(), returns));
            let now = self.shared.clock.now();
            let (slow, permissions) = tokio::join!(
                slow.unwrap_or_default().refresh(client, &name, now),
                client.permissions(),
            );
            {
                let mut current = current.lock().await;
                if current.removed {
                    return;
                }
                if let Some(readings) = &mut current.readings {
                    readings.slow = Some(slow);
                    current.unsaved = true;
                    self.publish_readings(&current);
                }
                if let Ok(permissions) = permissions {
                    current.missing = missing_privileges(&permissions, &name);
                    self.publish(&current);
                }
            }
            let every = self.shared.timing.updates;
            if last_updates.is_some_and(|(at, seen)| at.elapsed() < every && seen == returns) {
                continue;
            }
            match NodeUpdates::read(client, id, &name, now).await {
                Ok(updates) => {
                    last_updates = Some((Instant::now(), returns));
                    let current = current.lock().await;
                    self.set_updates(&current, Some(updates)).await;
                }
                // It tries again with the next slow readings.
                Err(error) => tracing::debug!("server {id}: cannot read its updates: {error}"),
            }
        }
    }

    pub(crate) fn guests(&self) -> &Guests {
        &self.shared.guests
    }

    pub(crate) fn timing(&self) -> &Timing {
        &self.shared.timing
    }

    pub(crate) fn now(&self) -> i64 {
        self.shared.clock.now()
    }

    /// The name that Proxmox gives to a node, if the node is on.
    pub(crate) fn online_node(&self, id: i64) -> Option<String> {
        let views = lock(&self.shared.views);
        let view = views.get(&id)?;
        matches!(view.view, View::Online { .. }).then(|| view.node.pve_node.clone())
    }

    pub(crate) async fn client(&self, id: i64) -> Option<PveClient> {
        let client = self.shared.store.client(id).await;
        client
            .inspect_err(|error| tracing::error!("server {id}: {error:#}"))
            .ok()
    }

    async fn record(&self, current: &mut Current, answer: Result<NodeStatus, PveError>) {
        let failed = answer.is_err();
        let event = match answer {
            Ok(status) => {
                let uptime = status.uptime;
                let now = self.shared.clock.now();
                current.last_seen = Some(now);
                let slow = current.readings.take().and_then(|old| old.slow);
                current.readings = Some(Readings::new(now, &status, slow));
                current.unsaved = true;
                current.status = Some(status);
                Event::ProbeOk { uptime }
            }
            Err(PveError::Unreachable(_)) => Event::ProbeUnreachable,
            Err(PveError::FingerprintMismatch { found }) => {
                Event::ProbeRejected(Problem::FingerprintChanged(found))
            }
            Err(PveError::Unauthorized) => Event::ProbeRejected(Problem::Unauthorized),
            Err(PveError::Forbidden(text)) => Event::ProbeRejected(Problem::Forbidden(text)),
            Err(error) => Event::ProbeRejected(Problem::Other(error.to_string())),
        };
        let was_online = current.is_online();
        self.apply(current, event).await;
        if current.is_online() {
            if !was_online {
                current.returns += 1;
            }
            self.publish_readings(current);
        }
        let save = self.shared.timing.save;
        let due = current.last_save.is_none_or(|at| at.elapsed() >= save);
        let complete = current
            .readings
            .as_ref()
            .is_some_and(|readings| readings.slow.is_some());
        // The first failure can be the start of a long time off.
        if current.unsaved && (failed || (due && complete)) {
            self.save_readings(current).await;
        }
    }

    async fn apply(&self, current: &mut Current, event: Event) {
        current.state.apply(event, self.shared.clock.now());
        self.save(current).await;
    }

    /// Saves before it publishes, so the pages never see a state that a restart would lose.
    async fn save(&self, current: &mut Current) {
        if current.removed {
            return;
        }
        let saved = current.state.saved();
        if saved != current.saved {
            let id = current.node.id;
            match self.shared.store.save_state(id, saved).await {
                Ok(()) => current.saved = saved,
                Err(error) => tracing::error!("server {id}: cannot save its state: {error:#}"),
            }
        }
        self.publish(current);
    }

    async fn set_updates(&self, current: &Current, mut updates: Option<NodeUpdates>) {
        if current.removed {
            return;
        }
        let id = current.node.id;
        if let Some(new) = &mut updates {
            // A node forgets its old tasks, but what it said once is still true.
            let old = lock(&self.shared.updates).get(&id).cloned();
            new.checked_at = new
                .checked_at
                .or(old.as_ref().and_then(|old| old.checked_at));
            if new.list_needs_root
                && new.listed_at.is_none()
                && let Some(old) = old
            {
                new.listed_at = old.listed_at;
                new.packages = old.packages.clone();
            }
        }
        if let Err(error) = self.shared.store.save_updates(id, updates.as_ref()).await {
            tracing::error!("server {id}: cannot save its updates: {error:#}");
        }
        self.publish_updates(id, updates);
    }

    fn publish_updates(&self, id: i64, updates: Option<NodeUpdates>) {
        let mut all = lock(&self.shared.updates);
        match updates {
            Some(updates) => all.insert(id, Arc::new(updates)),
            None => all.remove(&id),
        };
        drop(all);
        self.shared.updates_changes.send_modify(|count| *count += 1);
    }

    async fn save_readings(&self, current: &mut Current) {
        if current.removed {
            return;
        }
        let id = current.node.id;
        let saving = self
            .shared
            .store
            .save_readings(id, current.readings.as_ref());
        match saving.await {
            Ok(()) => {
                current.unsaved = false;
                current.last_save = Some(Instant::now());
            }
            Err(error) => tracing::error!("server {id}: cannot save its readings: {error:#}"),
        }
    }

    fn publish_readings(&self, current: &Current) {
        if current.removed {
            return;
        }
        let readings = current.readings.clone().map(Arc::new);
        let mut all = lock(&self.shared.readings);
        if readings.is_none() && !all.contains_key(&current.node.id) {
            return;
        }
        let id = current.node.id;
        let number = all.get(&id).map_or(0, |(_, number, _)| number + 1);
        all.insert(id, (id, number, readings));
        drop(all);
        self.shared
            .readings_changes
            .send_modify(|count| *count += 1);
    }

    fn publish(&self, current: &Current) {
        let new = current.view();
        let uptime = new.uptime.unwrap_or_default();
        let guests = &self.shared.guests;
        let returned = guests.set_node(new.node.id, current.is_online(), uptime);
        let old = lock(&self.shared.views).insert(new.node.id, new.clone());
        // Uptime and last contact change at every poll. They are not news by themselves.
        let news = old.is_none_or(|old| {
            NodeView {
                last_seen: new.last_seen,
                uptime: new.uptime,
                ..old
            } != new
        });
        if news {
            self.shared.changes.send_modify(|count| *count += 1);
        }
        if returned && let Some(returned) = guests.returned(new.node.id) {
            returned.notify_one();
        }
    }
}

/// Exclusive use of one node, to check its state and act on it in one step.
pub struct Acting {
    poller: Poller,
    current: OwnedMutexGuard<Current>,
}

impl Acting {
    pub fn node(&self) -> &Node {
        &self.current.node
    }

    pub fn view(&self) -> View {
        self.current.state.view()
    }

    pub fn node_view(&self) -> NodeView {
        self.current.view()
    }

    pub async fn apply(&mut self, event: Event) {
        self.poller.apply(&mut self.current, event).await;
    }

    pub fn state(&self) -> NodeState {
        self.current.state.clone()
    }

    pub async fn undo(&mut self, state: NodeState) {
        self.current.state = state;
        self.poller.save(&mut self.current).await;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
