//! Asks every node how it is, and tells the open pages when something changes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, watch};
use tokio::task::AbortHandle;
use tokio::time::MissedTickBehavior;

use crate::clock::Clock;
use crate::nodes::{Node, NodeStore};
use crate::pve::{NodeStatus, PveError};
use crate::state::{Event, NodeState, Problem, Saved, View};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeView {
    pub node: Node,
    pub view: View,
    pub last_seen: Option<i64>,
    pub uptime: Option<u64>,
    pub pve_version: Option<String>,
}

#[derive(Clone)]
pub struct Poller {
    shared: Arc<Shared>,
}

struct Shared {
    store: NodeStore,
    clock: Arc<dyn Clock>,
    interval: Duration,
    watched: Mutex<HashMap<i64, Watched>>,
    /// What the pages see. A node leaves it when it is removed.
    views: Mutex<HashMap<i64, NodeView>>,
    changes: watch::Sender<u64>,
}

struct Watched {
    current: Arc<AsyncMutex<Current>>,
    task: AbortHandle,
}

struct Current {
    node: Node,
    state: NodeState,
    saved: Saved,
    last_seen: Option<i64>,
    status: Option<NodeStatus>,
    removed: bool,
}

impl Current {
    fn view(&self) -> NodeView {
        let status = self.status.as_ref();
        NodeView {
            node: self.node.clone(),
            view: self.state.view(),
            last_seen: self.last_seen,
            uptime: status.map(|status| status.uptime),
            pve_version: status.and_then(NodeStatus::version),
        }
    }
}

impl Poller {
    pub fn new(store: NodeStore, clock: Arc<dyn Clock>, interval: Duration) -> Poller {
        Poller {
            shared: Arc::new(Shared {
                store,
                clock,
                interval,
                watched: Mutex::default(),
                views: Mutex::default(),
                changes: watch::Sender::new(0),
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
            watched.task.abort();
        }
    }

    /// Takes over the saved configuration after a node was added or edited, and polls it now.
    pub async fn reload(&self, id: i64) -> Result<()> {
        // An answer from the old address must not count for the new one.
        if let Some(watched) = lock(&self.shared.watched).get(&id) {
            watched.task.abort();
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
            watched.task.abort();
            watched.task = self.spawn(id, watched.current.clone());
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
            removed: false,
        };
        self.publish(&current);
        let current = Arc::new(AsyncMutex::new(current));
        let task = self.spawn(id, current.clone());
        if let Some(old) = lock(&self.shared.watched).insert(id, Watched { current, task }) {
            old.task.abort();
        }
        Ok(())
    }

    /// Forgets a node. An answer that is still on its way is dropped.
    pub async fn remove(&self, id: i64) {
        let Some(watched) = lock(&self.shared.watched).remove(&id) else {
            return;
        };
        watched.task.abort();
        watched.current.lock().await.removed = true;
        lock(&self.shared.views).remove(&id);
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

    /// Holds a node still: until the result is dropped, nothing else changes its state.
    pub async fn act(&self, id: i64) -> Option<Acting> {
        let current = lock(&self.shared.watched).get(&id)?.current.clone();
        let current = current.lock_owned().await;
        (!current.removed).then(|| Acting {
            poller: self.clone(),
            current,
        })
    }

    fn spawn(&self, id: i64, current: Arc<AsyncMutex<Current>>) -> AbortHandle {
        let poller = self.clone();
        let task = tokio::spawn(async move {
            let mut ticks = tokio::time::interval(poller.shared.interval);
            ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
            let mut client = None;
            loop {
                ticks.tick().await;
                if client.is_none() {
                    client = match poller.shared.store.client(id).await {
                        Ok(client) => Some(client),
                        Err(error) => {
                            tracing::error!("server {id}: {error:#}");
                            None
                        }
                    };
                }
                let Some(client) = &client else { continue };
                let name = current.lock().await.node.pve_node.clone();
                let answer = client.node_status(&name).await;
                poller.record(&mut *current.lock().await, answer).await;
            }
        });
        task.abort_handle()
    }

    async fn record(&self, current: &mut Current, answer: Result<NodeStatus, PveError>) {
        let event = match answer {
            Ok(status) => {
                let uptime = status.uptime;
                current.last_seen = Some(self.shared.clock.now());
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
        self.apply(current, event).await;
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

    fn publish(&self, current: &Current) {
        let new = current.view();
        let old = lock(&self.shared.views).insert(new.node.id, new.clone());
        // Uptime and last contact change at every poll. They are not news by themselves.
        let news = old.is_none_or(|old| {
            (&old.node, &old.view, &old.pve_version) != (&new.node, &new.view, &new.pve_version)
        });
        if news {
            self.shared.changes.send_modify(|count| *count += 1);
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
