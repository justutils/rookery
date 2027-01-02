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
use crate::agents::Summary;
use crate::auth;

/// Sends everything at once, and then whatever changes.
pub async fn events(
    Admin(session): Admin,
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut nodes = state.poller.subscribe();
    let mut readings = state.poller.subscribe_readings();
    let mut dashboard = state.dashboard.subscribe();
    let mut views = state.views.subscribe();
    views.mark_changed();
    let mut updates = state.poller.subscribe_updates();
    let mut jobs = state.jobs.subscribe();
    let mut settings = state.settings.subscribe();
    jobs.mark_changed();
    settings.mark_changed();
    let mut agents = state.agents.subscribe();
    agents.mark_changed();
    let mut guests = state.guests.subscribe();
    guests.mark_changed();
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
        views,
        updates,
        guests,
        agents,
        sent_agents: None,
        jobs,
        settings,
        sent: HashMap::new(),
        sent_guests: HashMap::new(),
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
    views: watch::Receiver<u64>,
    updates: watch::Receiver<u64>,
    guests: watch::Receiver<u64>,
    agents: watch::Receiver<u64>,
    sent_agents: Option<Vec<Summary>>,
    jobs: watch::Receiver<u64>,
    settings: watch::Receiver<u64>,
    /// The number of the last readings sent, for each node.
    sent: HashMap<i64, u64>,
    /// The same for the guests.
    sent_guests: HashMap<i64, u64>,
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
                result = self.guests.changed() => {
                    result.ok()?;
                    let numbers = self.state.guests.numbers();
                    self.sent_guests.retain(|id, _| numbers.iter().any(|(other, _)| other == id));
                    for (node_id, number) in numbers {
                        if self.sent_guests.insert(node_id, number) != Some(number)
                            && let Some(guests) = self.state.guests.of_node(node_id)
                        {
                            self.send("guests", guests)?;
                        }
                    }
                }
                result = self.agents.changed() => {
                    result.ok()?;
                    self.send_agents()?;
                }
                result = self.jobs.changed() => {
                    result.ok()?;
                    let jobs = self.state.jobs.snapshot();
                    self.send("jobs", jobs)?;
                }
                result = self.settings.changed() => {
                    result.ok()?;
                    let settings = self.state.settings.get().await;
                    self.send("settings", settings.ok()?)?;
                }
                result = self.updates.changed() => {
                    result.ok()?;
                    let updates = self.state.poller.updates();
                    let summaries: Vec<_> = updates.iter().map(|node| node.summary(&self.state)).collect();
                    self.send("updates", summaries)?;
                }
                result = self.dashboard.changed() => {
                    result.ok()?;
                    let dashboard = self.state.dashboard.get().await;
                    self.send("dashboard", dashboard.ok()?)?;
                }
                result = self.views.changed() => {
                    result.ok()?;
                    let views = self.state.views.list().await;
                    self.send("views", views.ok()?)?;
                }
                _ = self.checks.tick() => {
                    // A logout in another page must also end this one.
                    let now = self.state.clock.now();
                    let open = auth::is_open(&self.state.db, self.token.clone(), now);
                    if !open.await.ok()? {
                        return None;
                    }
                    // An agent becomes silent without an event.
                    self.send_agents()?;
                    // The page notices a dead connection when these stop. It cannot see comments.
                    self.waiting.push_back(Event::default().event("ping").data("{}"));
                }
            }
        }
    }

    fn send_agents(&mut self) -> Option<()> {
        let now = self.state.agents.summaries(self.state.clock.now());
        if self.sent_agents.as_ref() == Some(&now) {
            return Some(());
        }
        self.send("guest_updates", &now)?;
        self.sent_agents = Some(now);
        Some(())
    }

    fn send(&mut self, name: &str, data: impl serde::Serialize) -> Option<()> {
        let event = Event::default().event(name).json_data(data).ok()?;
        self.waiting.push_back(event);
        Some(())
    }
}
