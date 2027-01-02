//! The filters of a page, saved with a name. They are the same on every device.

use anyhow::{Result, bail};
use rusqlite::{Connection, ErrorCode, params};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::db::Db;

const MOST_VIEWS: usize = 50;
const LONGEST_NAME: usize = 40;
const LONGEST_QUERY: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct View {
    pub id: i64,
    pub name: String,
    pub page: Page,
    /// What the address of the page has after the question mark. Only the page reads it.
    pub query: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    Guests,
    Logs,
}

impl Page {
    fn as_str(self) -> &'static str {
        match self {
            Page::Guests => "guests",
            Page::Logs => "logs",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ViewError {
    #[error("Another view has this name")]
    Exists,
    #[error("This view does not exist")]
    NotFound,
    #[error("There are {MOST_VIEWS} views already")]
    TooMany,
    #[error("A name has 1 to {LONGEST_NAME} characters, and its filters up to {LONGEST_QUERY}")]
    Invalid,
}

#[derive(Clone)]
pub struct ViewStore {
    db: Db,
    changes: watch::Sender<u64>,
}

impl ViewStore {
    pub fn new(db: Db) -> ViewStore {
        ViewStore {
            db,
            changes: watch::Sender::new(0),
        }
    }

    pub async fn list(&self) -> Result<Vec<View>> {
        self.db.call(|connection| read(connection)).await
    }

    pub async fn insert(&self, name: &str, page: Page, query: &str) -> Result<View> {
        let (name, query) = checked(name, query)?;
        let insert = move |connection: &mut Connection| {
            let transaction = connection.transaction()?;
            if read(&transaction)?.len() >= MOST_VIEWS {
                bail!(ViewError::TooMany);
            }
            let sql = "INSERT INTO views (name, page, query) VALUES (?1, ?2, ?3)";
            let added = transaction.execute(sql, params![name, page.as_str(), query]);
            added.map_err(taken)?;
            let id = transaction.last_insert_rowid();
            transaction.commit()?;
            Ok(View {
                id,
                name,
                page,
                query,
            })
        };
        let view = self.db.call(insert).await?;
        self.changed();
        Ok(view)
    }

    pub async fn update(&self, id: i64, name: &str, query: &str) -> Result<()> {
        let (name, query) = checked(name, query)?;
        let update = move |connection: &mut Connection| {
            let sql = "UPDATE views SET name = ?1, query = ?2 WHERE id = ?3";
            let changed = connection.execute(sql, params![name, query, id]);
            if changed.map_err(taken)? == 0 {
                bail!(ViewError::NotFound);
            }
            Ok(())
        };
        self.db.call(update).await?;
        self.changed();
        Ok(())
    }

    pub async fn delete(&self, id: i64) -> Result<()> {
        let delete = move |connection: &mut Connection| {
            if connection.execute("DELETE FROM views WHERE id = ?1", [id])? == 0 {
                bail!(ViewError::NotFound);
            }
            Ok(())
        };
        self.db.call(delete).await?;
        self.changed();
        Ok(())
    }

    fn changed(&self) {
        self.changes.send_modify(|count| *count += 1);
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

fn read(connection: &Connection) -> Result<Vec<View>> {
    let sql = "SELECT id, name, page, query FROM views ORDER BY name COLLATE NOCASE";
    let mut statement = connection.prepare(sql)?;
    let views = statement.query_map([], |row| {
        let page: String = row.get(2)?;
        Ok(View {
            id: row.get(0)?,
            name: row.get(1)?,
            page: if page == "logs" {
                Page::Logs
            } else {
                Page::Guests
            },
            query: row.get(3)?,
        })
    })?;
    Ok(views.collect::<Result<_, _>>()?)
}

fn checked(name: &str, query: &str) -> Result<(String, String)> {
    let name = name.trim();
    let good = !name.is_empty()
        && name.chars().count() <= LONGEST_NAME
        && query.chars().count() <= LONGEST_QUERY
        && !name.chars().chain(query.chars()).any(char::is_control);
    if !good {
        bail!(ViewError::Invalid);
    }
    Ok((name.to_owned(), query.to_owned()))
}

fn taken(error: rusqlite::Error) -> anyhow::Error {
    match error.sqlite_error_code() {
        Some(ErrorCode::ConstraintViolation) => ViewError::Exists.into(),
        _ => error.into(),
    }
}
