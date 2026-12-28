//! Reads the guests of a node and their addresses.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::StreamExt;
use futures_util::stream;
use tokio::sync::Notify;
use tokio::time::{Interval, MissedTickBehavior};

use crate::guest_store::needs_agent;
use crate::guests::{AddressProblem, has_agent};
use crate::poller::Poller;
use crate::pve::{GuestStatus, PveClient, PveError};

impl Poller {
    /// Reads the list again and again while the node is on.
    pub(crate) async fn read_guests_forever(self, id: i64) {
        let mut ticks = self.ticks();
        let mut client = None;
        loop {
            let returned = wait(&mut ticks, self.guests().returned(id)).await;
            if let Some(node) = self.online_node(id) {
                if client.is_none() {
                    client = self.client(id).await;
                }
                if let Some(client) = &client {
                    match self.read_list(id, client, &node).await {
                        Err(error) => {
                            tracing::debug!("server {id}: cannot read its guests: {error}");
                        }
                        Ok(()) if returned => {
                            if let Some(listed) = self.guests().listed(id) {
                                listed.notify_one();
                            }
                        }
                        Ok(()) => {}
                    }
                }
            }
            self.guests().save_if_due(id, self.timing().save).await;
        }
    }

    /// Apart from the list, because a guest that hangs can take long to answer.
    pub(crate) async fn read_addresses_forever(self, id: i64) {
        let mut ticks = self.ticks();
        let mut client = None;
        loop {
            wait(&mut ticks, self.guests().listed(id)).await;
            let Some(node) = self.online_node(id) else {
                continue;
            };
            if client.is_none() {
                client = self.client(id).await;
            }
            let Some(client) = &client else { continue };
            let due = self.guests().take_due(id, self.timing().addresses);
            stream::iter(due)
                .for_each_concurrent(None, |guest| async {
                    let guest = guest;
                    self.read_addresses(id, client, &node, &guest).await;
                })
                .await;
        }
    }

    /// Reads the list now, for example because an action has just ended.
    pub async fn read_guests(&self, id: i64) -> Result<(), PveError> {
        if let Some(node) = self.online_node(id)
            && let Some(client) = self.client(id).await
        {
            self.read_list(id, &client, &node).await?;
        }
        Ok(())
    }

    async fn read_list(&self, id: i64, client: &PveClient, node: &str) -> Result<(), PveError> {
        let Some(reading) = self.guests().reading_lock(id) else {
            return Ok(());
        };
        let _reading = reading.lock().await;
        let list = client.guests(node).await?;
        let mut configs = HashMap::new();
        for guest in self.guests().doubtful(id, &list) {
            if let Ok(config) = client.running_config(node, guest.id()).await {
                configs.insert(guest.vmid, config);
            }
        }
        // A node that shuts down still answers while it stops its guests.
        let stopping = self.guests().near_alarm(id, &list)
            && client.is_stopping_all(node).await.unwrap_or(false);
        self.guests()
            .set_list(id, list, &configs, !stopping, self.now());
        Ok(())
    }

    /// Reads the addresses of one guest now, for example because its page was opened.
    pub async fn read_addresses_of(&self, id: i64, guest: &GuestStatus) {
        if let Some(node) = self.online_node(id)
            && let Some(client) = self.client(id).await
        {
            self.read_addresses(id, &client, &node, guest).await;
        }
    }

    async fn read_addresses(&self, id: i64, client: &PveClient, node: &str, guest: &GuestStatus) {
        let Some(readers) = self.guests().readers(id) else {
            return;
        };
        let Ok(_reader) = readers.acquire().await else {
            return;
        };
        let config = match client.running_config(node, guest.id()).await {
            Ok(config) => config,
            Err(error) => {
                tracing::debug!("guest {}: cannot read its options: {error}", guest.vmid);
                return;
            }
        };
        let live = if !guest.running || guest.template {
            Err(AddressProblem::NeverSeen)
        } else if needs_agent(guest) && !has_agent(&config) {
            Err(AddressProblem::NoAgent)
        } else {
            let live = client.interfaces(node, guest.id()).await;
            live.map_err(|error| match error {
                PveError::Forbidden(_) => AddressProblem::MissingPrivilege,
                _ if needs_agent(guest) => AddressProblem::AgentSilent,
                _ => AddressProblem::NeverSeen,
            })
        };
        let retry = self.timing().poll * 2;
        self.guests()
            .set_networks(id, guest, &config, live, self.now(), retry);
    }

    fn ticks(&self) -> Interval {
        let mut ticks = tokio::time::interval(self.timing().poll);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        ticks
    }
}

/// Waits for the next tick or for the news, and says whether it was the news.
async fn wait(ticks: &mut Interval, news: Option<Arc<Notify>>) -> bool {
    let news = async {
        match news {
            Some(news) => news.notified().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = ticks.tick() => false,
        () = news => true,
    }
}
