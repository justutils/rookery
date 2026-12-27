//! The last values that each node gave, kept for when it is off.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::nodes::NodeStore;
use crate::pve::{GuestStatus, NodeStatus, PveClient, Range, Storage};

const TABLE: &str = "readings";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Readings {
    pub at: i64,
    /// From 0 to 1, over all the cores.
    pub cpu: f64,
    pub cores: u32,
    pub memory_used: u64,
    pub memory_total: u64,
    pub root_used: u64,
    pub root_total: u64,
    pub slow: Option<Slow>,
}

/// What is read less often, because it can make the node wait. `None` was never read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Slow {
    /// When each part was last read.
    pub storages_at: Option<i64>,
    pub guests_at: Option<i64>,
    pub net_at: Option<i64>,
    pub storages: Option<Vec<Storage>>,
    pub guests: Option<Vec<GuestStatus>>,
    /// Bytes per second.
    pub net_in: Option<f64>,
    pub net_out: Option<f64>,
}

impl Readings {
    pub fn new(at: i64, status: &NodeStatus, slow: Option<Slow>) -> Readings {
        Readings {
            at,
            cpu: status.cpu,
            cores: status.cores(),
            memory_used: status.memory.used,
            memory_total: status.memory.total,
            root_used: status.rootfs.used,
            root_total: status.rootfs.total,
            slow,
        }
    }
}

impl Slow {
    /// Reads everything again. What fails keeps its old value, and its time does not move.
    pub async fn refresh(self, client: &PveClient, node: &str, now: i64) -> Slow {
        let (storages, guests, history) = tokio::join!(
            client.storages(node),
            client.guests(node),
            client.history(node, Range::Hour),
        );
        let at = |read: bool, old: Option<i64>| if read { Some(now) } else { old };
        let storages_at = at(storages.is_ok(), self.storages_at);
        let guests_at = at(guests.is_ok(), self.guests_at);
        let net_at = at(history.is_ok(), self.net_at);
        for error in [
            storages.as_ref().err(),
            guests.as_ref().err(),
            history.as_ref().err(),
        ]
        .into_iter()
        .flatten()
        {
            tracing::debug!("{node}: {error}");
        }
        let (net_in, net_out) = match history {
            Ok(rows) => rows
                .iter()
                .rev()
                .find_map(|row| Some((row.net_in?, row.net_out?)))
                .unzip(),
            Err(_) => (self.net_in, self.net_out),
        };
        Slow {
            storages_at,
            guests_at,
            net_at,
            storages: storages.ok().or(self.storages),
            guests: guests
                .ok()
                .map(|guests| guests.into_iter().filter(|guest| !guest.template).collect())
                .or(self.guests),
            net_in,
            net_out,
        }
    }
}

impl NodeStore {
    pub async fn saved_readings(&self, id: i64) -> Result<Option<Readings>> {
        self.load_last(TABLE, id).await
    }

    /// `None` forgets them.
    pub async fn save_readings(&self, id: i64, readings: Option<&Readings>) -> Result<()> {
        self.save_last(TABLE, id, readings).await
    }

    /// Values written by another version may not be readable. They are only the last ones.
    pub(crate) async fn load_last<T: DeserializeOwned>(
        &self,
        table: &'static str,
        id: i64,
    ) -> Result<Option<T>> {
        let load = move |connection: &mut Connection| {
            let sql = format!("SELECT data FROM {table} WHERE node_id = ?1");
            let text = connection.query_row(&sql, [id], |row| row.get(0));
            Ok(text.optional()?)
        };
        let text: Option<String> = self.db.call(load).await?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    pub(crate) async fn save_last<T: Serialize>(
        &self,
        table: &'static str,
        id: i64,
        value: Option<&T>,
    ) -> Result<()> {
        let text = value.map(serde_json::to_string).transpose()?;
        self.db
            .call(move |connection| {
                match text {
                    Some(text) => connection.execute(
                        &format!(
                            "INSERT INTO {table} (node_id, data) VALUES (?1, ?2)
                             ON CONFLICT (node_id) DO UPDATE SET data = excluded.data"
                        ),
                        params![id, text],
                    )?,
                    None => connection
                        .execute(&format!("DELETE FROM {table} WHERE node_id = ?1"), [id])?,
                };
                Ok(())
            })
            .await
    }
}
