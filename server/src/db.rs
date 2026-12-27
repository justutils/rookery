//! The SQLite database: connection and schema.

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};

const MIGRATIONS: &[&str] = &[
    "
CREATE TABLE settings (key TEXT PRIMARY KEY, value BLOB NOT NULL);
CREATE TABLE sessions (
  token_hash BLOB PRIMARY KEY, csrf TEXT NOT NULL,
  created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);
CREATE TABLE nodes (
  id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE,
  host TEXT NOT NULL, port INTEGER NOT NULL, pve_node TEXT NOT NULL,
  fingerprint TEXT NOT NULL, token_id TEXT NOT NULL, token_secret BLOB NOT NULL,
  mode TEXT NOT NULL CHECK (mode IN ('always','on_demand')),
  mac TEXT, broadcast TEXT, hosts_panel INTEGER NOT NULL DEFAULT 0,
  stopped_by_user INTEGER NOT NULL DEFAULT 0,
  transition TEXT, transition_since INTEGER, start_failed INTEGER NOT NULL DEFAULT 0,
  UNIQUE (host, port));
CREATE UNIQUE INDEX one_panel_host ON nodes (hosts_panel) WHERE hosts_panel = 1;
",
    "
CREATE TABLE readings (
  node_id INTEGER PRIMARY KEY REFERENCES nodes (id) ON DELETE CASCADE,
  data TEXT NOT NULL);
",
    "
CREATE TABLE updates (
  node_id INTEGER PRIMARY KEY REFERENCES nodes (id) ON DELETE CASCADE,
  data TEXT NOT NULL);
",
    "
CREATE TABLE guests (
  node_id INTEGER NOT NULL REFERENCES nodes (id) ON DELETE CASCADE, vmid INTEGER NOT NULL,
  mode TEXT NOT NULL DEFAULT 'on_demand' CHECK (mode IN ('always','on_demand')),
  stopped_by_user INTEGER NOT NULL DEFAULT 0,
  labels TEXT NOT NULL DEFAULT '[]', links TEXT NOT NULL DEFAULT '[]',
  last TEXT NOT NULL,
  PRIMARY KEY (node_id, vmid));
CREATE TABLE jobs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  node_id INTEGER NOT NULL REFERENCES nodes (id) ON DELETE CASCADE,
  data TEXT NOT NULL);
",
];

#[derive(Clone)]
pub struct Db {
    connection: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        let mut connection =
            Connection::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut connection).with_context(|| format!("cannot use {}", path.display()))?;
        Ok(Db {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// Runs `work` on a blocking thread, so queries never hold up the network tasks.
    pub async fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let connection = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            work(&mut connection)
        })
        .await
        .context("a database task failed")?
    }
}

pub fn get_setting(connection: &Connection, key: &str) -> Result<Option<Vec<u8>>> {
    Ok(connection
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?)
}

pub fn set_setting(connection: &Connection, key: &str, value: &[u8]) -> Result<()> {
    connection.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn migrate(connection: &mut Connection) -> Result<()> {
    let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version as usize > MIGRATIONS.len() {
        bail!("the database was written by a newer version of Rookery");
    }
    for (index, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        let transaction = connection.transaction()?;
        transaction.execute_batch(migration)?;
        transaction.pragma_update(None, "user_version", index as u32 + 1)?;
        transaction.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrations_run_twice() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        drop(Db::open(&path).unwrap());
        let db = Db::open(&path).unwrap();
        let version: i64 = db
            .call(|c| Ok(c.pragma_query_value(None, "user_version", |row| row.get(0))?))
            .await
            .unwrap();
        assert_eq!(version as usize, MIGRATIONS.len());
    }

    #[test]
    fn newer_database_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        drop(Db::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        assert!(Db::open(&path).is_err());
    }
}
