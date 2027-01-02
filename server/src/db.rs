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
    "
ALTER TABLE nodes ADD COLUMN api_prefix INTEGER NOT NULL DEFAULT 0;
ALTER TABLE nodes ADD COLUMN api_name TEXT;
UPDATE nodes SET api_prefix = (SELECT COUNT(*) FROM nodes older WHERE older.id <= nodes.id);
CREATE UNIQUE INDEX one_api_prefix ON nodes (api_prefix);
INSERT INTO settings (key, value)
  SELECT 'last_api_prefix', CAST(CAST(COUNT(*) AS TEXT) AS BLOB) FROM nodes;
",
    "
ALTER TABLE guests ADD COLUMN identity INTEGER NOT NULL DEFAULT 0;
UPDATE guests SET identity = (random() & 0x7fffffffffffffff) | 1;
CREATE TABLE api_tokens (
  id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, hash BLOB NOT NULL,
  created_at INTEGER NOT NULL, expires_at INTEGER, last_used INTEGER);
CREATE TABLE api_grants (
  token_id INTEGER NOT NULL REFERENCES api_tokens (id) ON DELETE CASCADE,
  node_id INTEGER REFERENCES nodes (id) ON DELETE CASCADE,
  vmid INTEGER, identity INTEGER, privileges TEXT NOT NULL);
CREATE TABLE api_actions (
  id INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT NOT NULL);
",
    "CREATE TABLE api_tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  token_id INTEGER NOT NULL REFERENCES api_tokens (id) ON DELETE CASCADE,
  node_id INTEGER NOT NULL REFERENCES nodes (id) ON DELETE CASCADE,
  upid TEXT NOT NULL);
CREATE INDEX api_tasks_of ON api_tasks (token_id, node_id, upid);
CREATE INDEX api_tasks_node ON api_tasks (node_id);
INSERT INTO api_tasks (token_id, node_id, upid)
  SELECT t.id, n.id, a.data ->> 'upid' FROM api_actions a
  JOIN api_tokens t ON t.id = a.data ->> 'token_id'
  JOIN nodes n ON n.id = a.data ->> 'node_id'
  WHERE a.data ->> 'upid' IS NOT NULL ORDER BY a.id;
",
    "CREATE TABLE upgrades (
  node_id INTEGER PRIMARY KEY REFERENCES nodes (id) ON DELETE CASCADE,
  data TEXT NOT NULL);
",
    "CREATE TABLE agents (
  node_id INTEGER NOT NULL REFERENCES nodes (id) ON DELETE CASCADE, vmid INTEGER NOT NULL,
  identity INTEGER NOT NULL, key_hash BLOB NOT NULL, joined_at INTEGER NOT NULL,
  report TEXT, PRIMARY KEY (node_id, vmid));
ALTER TABLE jobs ADD COLUMN output TEXT;
",
    "ALTER TABLE nodes ADD COLUMN grouped TEXT;",
    "CREATE TABLE views (
  id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, page TEXT NOT NULL,
  query TEXT NOT NULL);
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

    #[tokio::test]
    async fn old_nodes_get_prefixes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let old = Connection::open(&path).unwrap();
        for migration in &MIGRATIONS[..4] {
            old.execute_batch(migration).unwrap();
        }
        old.pragma_update(None, "user_version", 4).unwrap();
        for id in [3, 7] {
            let sql = "INSERT INTO nodes (id, name, host, port, pve_node, fingerprint, token_id,
                                          token_secret, mode)
                       VALUES (?1, ?1, ?1, 8006, 'pve', '', '', x'', 'always')";
            old.execute(sql, [id]).unwrap();
        }
        drop(old);
        let read = |c: &mut Connection| {
            let mut statement = c.prepare("SELECT api_prefix FROM nodes ORDER BY id")?;
            let rows = statement.query_map([], |row| row.get(0))?;
            let prefixes = rows.collect::<Result<Vec<u16>, _>>()?;
            Ok((prefixes, get_setting(c, "last_api_prefix")?))
        };
        let (prefixes, last) = Db::open(&path).unwrap().call(read).await.unwrap();
        assert_eq!(prefixes, [1, 2]);
        assert_eq!(last.as_deref(), Some(&b"2"[..]));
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

    #[tokio::test]
    async fn tasks_of_tokens_survive_the_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let old = Connection::open(&path).unwrap();
        let before = MIGRATIONS
            .iter()
            .position(|one| one.contains("TABLE api_tasks"));
        let before = before.unwrap();
        for migration in &MIGRATIONS[..before] {
            old.execute_batch(migration).unwrap();
        }
        old.pragma_update(None, "user_version", before as u32)
            .unwrap();
        old.execute_batch(
            "INSERT INTO nodes (id, name, host, port, pve_node, fingerprint, token_id,
               token_secret, mode)
               VALUES (5, 'a', '192.0.2.10', 8006, 'node-a', '', '', x'00', 'always');
             INSERT INTO api_tokens (id, name, hash, created_at) VALUES (1, 'one', x'00', 0);
             INSERT INTO api_actions (data) VALUES
               ('{\"token_id\":1,\"node_id\":5,\"upid\":\"UPID:a\"}'),
               ('{\"token_id\":1,\"node_id\":5,\"upid\":null}'),
               ('{\"token_id\":2,\"node_id\":5,\"upid\":\"UPID:gone\"}');",
        )
        .unwrap();
        drop(old);
        let db = Db::open(&path).unwrap();
        let tasks = db.call(|connection| {
            let mut all = connection.prepare("SELECT upid FROM api_tasks")?;
            let all = all.query_map([], |row| row.get::<_, String>(0))?;
            Ok(all.collect::<rusqlite::Result<Vec<_>>>()?)
        });
        assert_eq!(tasks.await.unwrap(), ["UPID:a"]);
    }
}
