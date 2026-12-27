//! The last values that each node gave, kept for when it is off.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::nodes::NodeStore;
use crate::pve::{GuestStatus, NodeStatus, PveClient, Range, Storage};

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
    /// When all of it was last read.
    pub at: i64,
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
    /// Reads everything again. What fails keeps its old value, and then `at` does not move.
    pub async fn refresh(self, client: &PveClient, node: &str, now: i64) -> Slow {
        let (storages, guests, history) = tokio::join!(
            client.storages(node),
            client.guests(node),
            client.history(node, Range::Hour),
        );
        let complete = storages.is_ok() && guests.is_ok() && history.is_ok();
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
            at: if complete { now } else { self.at },
            storages: storages.ok().or(self.storages),
            guests: guests.ok().or(self.guests),
            net_in,
            net_out,
        }
    }
}

impl NodeStore {
    /// Values written by another version may not be readable. They are only the last ones.
    pub async fn saved_readings(&self, id: i64) -> Result<Option<Readings>> {
        self.db
            .call(move |connection| {
                let sql = "SELECT data FROM readings WHERE node_id = ?1";
                let text: Option<String> = connection
                    .query_row(sql, [id], |row| row.get(0))
                    .optional()?;
                Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
            })
            .await
    }

    /// `None` forgets them.
    pub async fn save_readings(&self, id: i64, readings: Option<&Readings>) -> Result<()> {
        let text = readings.map(serde_json::to_string).transpose()?;
        self.db
            .call(move |connection| {
                match text {
                    Some(text) => connection.execute(
                        "INSERT INTO readings (node_id, data) VALUES (?1, ?2)
                         ON CONFLICT (node_id) DO UPDATE SET data = excluded.data",
                        params![id, text],
                    )?,
                    None => connection.execute("DELETE FROM readings WHERE node_id = ?1", [id])?,
                };
                Ok(())
            })
            .await
    }
}
