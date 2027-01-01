//! The packages that each node can update, and the checks that a user asks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::nodes::NodeStore;
use crate::pve::{
    Changes, HISTORY, Outcome, Package, PveClient, PveError, TaskState, Version, shorten,
};
use crate::upgrade::UpgradeState;

const TABLE: &str = "updates";
/// How long a check can last, in seconds.
const CHECK_LIMIT: i64 = 600;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeUpdates {
    pub node_id: i64,
    pub read_at: i64,
    /// When the node last downloaded the lists. Without it, an empty list means little.
    pub checked_at: Option<i64>,
    /// The node lists its updates only to root.
    #[serde(default)]
    pub list_needs_root: bool,
    /// When root last read such a list. Without it, what waits is unknown.
    #[serde(default)]
    pub listed_at: Option<i64>,
    pub packages: Vec<Package>,
    /// The kernel that a reboot would start.
    pub waiting_kernel: Option<String>,
}

/// What every open page needs. The packages are read only by who looks at the list.
#[derive(Serialize)]
pub struct Summary {
    node_id: i64,
    read_at: i64,
    checked_at: Option<i64>,
    list_needs_root: bool,
    listed_at: Option<i64>,
    count: usize,
    waiting_kernel: Option<String>,
    check: Option<CheckState>,
    upgrade: Option<UpgradeState>,
}

impl NodeUpdates {
    pub async fn read(
        client: &PveClient,
        node_id: i64,
        name: &str,
        now: i64,
    ) -> Result<NodeUpdates, PveError> {
        let (packages, checked_at, waiting_kernel) = tokio::try_join!(
            async {
                match client.pending_updates(name).await {
                    // Before 9.2.31 it takes a permission that the token must not have.
                    Err(PveError::Forbidden(_)) => Ok(None),
                    answer => answer.map(Some),
                }
            },
            client.last_update_check(name),
            client.waiting_kernel(name),
        )?;
        Ok(NodeUpdates {
            node_id,
            read_at: now,
            checked_at,
            list_needs_root: packages.is_none(),
            listed_at: None,
            packages: packages.unwrap_or_default(),
            waiting_kernel,
        })
    }

    pub fn summary(&self, state: &AppState) -> Summary {
        Summary {
            node_id: self.node_id,
            read_at: self.read_at,
            checked_at: self.checked_at,
            list_needs_root: self.list_needs_root,
            listed_at: self.listed_at,
            count: self.packages.len(),
            waiting_kernel: self.waiting_kernel.clone(),
            check: state.checks.state(self.node_id),
            upgrade: state.upgrade_of(self.node_id),
        }
    }
}

impl NodeStore {
    pub async fn saved_updates(&self, id: i64) -> Result<Option<NodeUpdates>> {
        self.load_last(TABLE, id).await
    }

    pub async fn save_updates(&self, id: i64, updates: Option<&NodeUpdates>) -> Result<()> {
        self.save_last(TABLE, id, updates).await
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CheckState {
    Running,
    /// Without a message, the node was still working after the longest time.
    Failed {
        message: String,
    },
}

/// The checks that a user asked with the password of root, and what they found.
#[derive(Clone, Default)]
pub struct Checks {
    states: Arc<Mutex<HashMap<i64, CheckState>>>,
    changes: Arc<Mutex<HashMap<i64, Found>>>,
    turns: Turns,
}

/// Who works on the packages of each node.
type Turns = Arc<Mutex<HashMap<i64, Work>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Check,
    /// From the login on, before there is a terminal.
    Install,
}

/// What the pending packages change.
#[derive(Clone)]
pub struct Found {
    pub at: i64,
    packages: Vec<Package>,
    pub list: Arc<Vec<Changes>>,
}

/// The right to work on the packages of a node. It ends when this is dropped.
pub struct Turn {
    turns: Turns,
    node_id: i64,
}

impl Drop for Turn {
    fn drop(&mut self) {
        lock(&self.turns).remove(&self.node_id);
    }
}

impl Checks {
    /// Only one check or installation at a time, on each node.
    pub fn enter(&self, node_id: i64, work: Work) -> Option<Turn> {
        let mut turns = lock(&self.turns);
        if turns.contains_key(&node_id) {
            return None;
        }
        turns.insert(node_id, work);
        Some(Turn {
            turns: self.turns.clone(),
            node_id,
        })
    }

    pub fn is_installing(&self, node_id: i64) -> bool {
        lock(&self.turns).get(&node_id) == Some(&Work::Install)
    }

    pub fn state(&self, node_id: i64) -> Option<CheckState> {
        lock(&self.states).get(&node_id).cloned()
    }

    /// Only the ones of these packages: another list has other changes.
    pub fn changes(&self, updates: &NodeUpdates) -> Option<Found> {
        let found = lock(&self.changes).get(&updates.node_id).cloned();
        found.filter(|found| found.packages == updates.packages)
    }

    pub fn remove_node(&self, node_id: i64) {
        lock(&self.states).remove(&node_id);
        lock(&self.changes).remove(&node_id);
    }

    /// Goes on when the page closes. `root` is dropped at the end.
    pub fn start(&self, state: &AppState, turn: Turn, node: String, root: PveClient) {
        let (state, id) = (state.clone(), turn.node_id);
        lock(&self.states).insert(id, CheckState::Running);
        state.poller.touch_updates();
        tokio::spawn(async move {
            let result = check(&state, id, &node, &root).await;
            drop(root);
            let mut states = lock(&state.checks.states);
            match result {
                Ok(()) => states.remove(&id),
                Err(mut message) => {
                    shorten(&mut message);
                    tracing::info!("server {id}: the check for updates failed: {message}");
                    states.insert(id, CheckState::Failed { message })
                }
            };
            drop(states);
            drop(turn);
            state.poller.touch_updates();
        });
    }
}

async fn check(state: &AppState, id: i64, node: &str, root: &PveClient) -> Result<(), String> {
    let started = state.clock.now();
    let text = |error: PveError| error.to_string();
    let upid = root.refresh_updates(node).await.map_err(text)?;
    loop {
        match root.task_state(node, &upid).await {
            Ok(TaskState::Ended { outcome, message }) => {
                if outcome == Outcome::Failed {
                    return Err(message);
                }
                break;
            }
            // It can come back before the end.
            Ok(TaskState::Running) | Err(PveError::Unreachable(_)) => {}
            Err(error) => return Err(text(error)),
        }
        if state.clock.now() - started > CHECK_LIMIT {
            return Err(String::new());
        }
        tokio::time::sleep(state.config.timing.follow).await;
    }
    let now = state.clock.now();
    let mut updates = NodeUpdates::read(root, id, node, now).await.map_err(text)?;
    let version = root.version().await.map_err(text)?;
    updates.listed_at = Some(now);
    updates.list_needs_root = needs_root(state, id, &version);
    let packages = updates.packages.clone();
    let changes = match version.is_at_least(HISTORY) {
        true => Some(root.pending_changes(node).await),
        false => None,
    };
    if let Some(Ok(list)) = &changes {
        let found = Found {
            at: now,
            packages,
            list: Arc::new(list.clone()),
        };
        lock(&state.checks.changes).insert(id, found);
    }
    state.poller.record_updates(updates).await;
    changes.transpose().map_err(text)?;
    Ok(())
}

/// Whether the token gets the list. What the node said to it last counts more than its version.
fn needs_root(state: &AppState, id: i64, version: &Version) -> bool {
    let last = state.poller.updates_of(id);
    last.map_or(!version.is_at_least(HISTORY), |last| last.list_needs_root)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
