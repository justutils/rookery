//! Live updates for the open pages.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;

use axum::extract::State;
use axum::response::sse::{Event, Sse};
use futures_util::stream::{self, Stream};
use serde_json::json;
use tokio::sync::watch;
use tokio::time::{Interval, MissedTickBehavior};

use super::Admin;
use crate::AppState;
use crate::auth;

/// Sends everything at once, and then whatever changes.
pub async fn events(
    Admin(session): Admin,
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut nodes = state.poller.subscribe();
    let mut readings = state.poller.subscribe_readings();
    let mut dashboard = state.dashboard.subscribe();
    let mut updates = state.poller.subscribe_updates();
    nodes.mark_changed();
    updates.mark_changed();
    dashboard.mark_changed();
    readings.mark_changed();
    let mut checks = tokio::time::interval(state.config.timing.keep_alive);
    checks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    checks.reset();
    let page = Page {
        state,
        token: session.token_hash,
        nodes,
        readings,
        dashboard,
        updates,
        sent: HashMap::new(),
        checks,
        waiting: VecDeque::new(),
    };
    Sse::new(stream::unfold(page, |mut page| async move {
        let event = page.next().await?;
        Some((Ok(event), page))
    }))
}

struct Page {
    state: AppState,
    token: Vec<u8>,
    nodes: watch::Receiver<u64>,
    readings: watch::Receiver<u64>,
    dashboard: watch::Receiver<u64>,
    updates: watch::Receiver<u64>,
    /// The number of the last readings sent, for each node.
    sent: HashMap<i64, u64>,
    checks: Interval,
    waiting: VecDeque<Event>,
}

impl Page {
    async fn next(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.waiting.pop_front() {
                return Some(event);
            }
            tokio::select! {
                result = self.nodes.changed() => {
                    result.ok()?;
                    let nodes = self.state.poller.snapshot();
                    self.send("nodes", nodes)?;
                }
                result = self.readings.changed() => {
                    result.ok()?;
                    let all = self.state.poller.readings();
                    self.sent.retain(|id, _| all.iter().any(|(other, ..)| other == id));
                    for (node_id, number, readings) in all {
                        if self.sent.insert(node_id, number) != Some(number) {
                            let readings = readings.as_deref();
                            self.send("readings", json!({ "node_id": node_id, "readings": readings }))?;
                        }
                    }
                }
                result = self.updates.changed() => {
                    result.ok()?;
                    let updates = self.state.poller.updates();
                    let summaries: Vec<_> = updates.iter().map(|node| node.summary()).collect();
                    self.send("updates", summaries)?;
                }
                result = self.dashboard.changed() => {
                    result.ok()?;
                    let dashboard = self.state.dashboard.get().await;
                    self.send("dashboard", dashboard.ok()?)?;
                }
                _ = self.checks.tick() => {
                    // A logout in another page must also end this one.
                    let now = self.state.clock.now();
                    let open = auth::is_open(&self.state.db, self.token.clone(), now);
                    if !open.await.ok()? {
                        return None;
                    }
                    // The page notices a dead connection when these stop. It cannot see comments.
                    self.waiting.push_back(Event::default().event("ping").data("{}"));
                }
            }
        }
    }

    fn send(&mut self, name: &str, data: impl serde::Serialize) -> Option<()> {
        let event = Event::default().event(name).json_data(data).ok()?;
        self.waiting.push_back(event);
        Some(())
    }
}
