//! What the tokens changed, or tried to.

use std::collections::HashSet;

use anyhow::Result;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::db::Db;

/// The older ones go away.
const KEEP: i64 = 1000;
/// Of each token.
const KEEP_TASKS: i64 = 10_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub time: i64,
    pub token_id: i64,
    pub token: String,
    pub method: String,
    /// As the documentation of Proxmox writes it.
    pub call: String,
    /// The name in the address, whether it exists or not.
    pub node: String,
    pub node_id: Option<i64>,
    pub vmid: Option<u32>,
    pub guest: String,
    /// The names of the parameters. Their values can be long or private.
    pub options: Vec<String>,
    pub status: u16,
    /// The text of an error.
    pub message: String,
    /// The task on the node.
    pub upid: Option<String>,
}

#[derive(Clone)]
pub struct Record {
    db: Db,
}

impl Record {
    pub fn new(db: Db) -> Record {
        Record { db }
    }

    pub async fn add(&self, entry: Entry) -> Result<()> {
        let text = serde_json::to_string(&entry)?;
        let insert = move |connection: &mut rusqlite::Connection| {
            let transaction = connection.transaction()?;
            transaction.execute("INSERT INTO api_actions (data) VALUES (?1)", [text])?;
            let oldest = transaction.last_insert_rowid() - KEEP;
            transaction.execute("DELETE FROM api_actions WHERE id <= ?1", [oldest])?;
            if let Some(upid) = &entry.upid {
                // The token or the node can be gone by now.
                let sql = "INSERT INTO api_tasks (token_id, node_id, upid)
                           SELECT t.id, n.id, ?3 FROM api_tokens t, nodes n
                           WHERE t.id = ?1 AND n.id = ?2";
                transaction.execute(sql, params![entry.token_id, entry.node_id, upid])?;
                let sql = "DELETE FROM api_tasks WHERE token_id = ?1 AND id <=
                           (SELECT id FROM api_tasks WHERE token_id = ?1
                            ORDER BY id DESC LIMIT 1 OFFSET ?2)";
                transaction.execute(sql, [entry.token_id, KEEP_TASKS])?;
            }
            Ok(transaction.commit()?)
        };
        self.db.call(insert).await
    }

    /// The latest first.
    pub async fn list(&self) -> Result<Vec<Entry>> {
        let read = |connection: &mut rusqlite::Connection| {
            let sql = "SELECT data FROM api_actions ORDER BY id DESC";
            let mut statement = connection.prepare(sql)?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        };
        let rows = self.db.call(read).await?;
        let entries = rows
            .iter()
            .filter_map(|text| serde_json::from_str(text).ok());
        Ok(entries.collect())
    }

    /// The tasks that a token started on a node.
    pub async fn tasks(&self, token_id: i64, node_id: i64) -> Result<HashSet<String>> {
        let read = move |connection: &mut rusqlite::Connection| {
            let sql = "SELECT upid FROM api_tasks WHERE token_id = ?1 AND node_id = ?2";
            let mut statement = connection.prepare(sql)?;
            let rows = statement.query_map(params![token_id, node_id], |row| row.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        };
        self.db.call(read).await
    }
}
