//! The layout of the dashboard, the same on every device.

use std::collections::HashSet;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::db::{Db, get_setting, set_setting};
use crate::pve::{Level, Range};

const SETTING: &str = "dashboard";
const COLUMNS: u8 = 12;
const MOST_WIDGETS: usize = 60;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Dashboard {
    /// Grows at every change. A page that saves says which one it started from.
    pub revision: u64,
    /// `None` until someone edits it: the page then shows its own first layout.
    pub widgets: Option<Vec<Widget>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub id: String,
    pub kind: Kind,
    /// Empty when the page should name it.
    pub title: String,
    /// `None` for all of them. A removed node stays here until the user removes the widget.
    pub node: Option<i64>,
    /// One value for all the nodes together.
    pub total: bool,
    pub range: Range,
    pub level: Level,
    pub x: u8,
    pub y: u16,
    pub w: u8,
    pub h: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Status,
    Cpu,
    Memory,
    Disk,
    Network,
    Guests,
    Links,
    Updates,
    Tasks,
    Log,
}

impl Kind {
    fn has_total(self) -> bool {
        matches!(self, Kind::Cpu | Kind::Memory | Kind::Network)
    }
}

/// Finds what is wrong in a layout.
fn check(widgets: &[Widget]) -> Result<(), &'static str> {
    if widgets.len() > MOST_WIDGETS {
        return Err("There are too many widgets");
    }
    let (mut ids, mut cells) = (HashSet::new(), HashSet::new());
    for widget in widgets {
        let id = &widget.id;
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if id.is_empty() || id.len() > 40 || !id.chars().all(plain) || !ids.insert(id) {
            return Err("A widget has an ID it cannot have");
        }
        if widget.title.chars().count() > 60 || widget.title.chars().any(char::is_control) {
            return Err("A title can have up to 60 characters");
        }
        if widget.total && (widget.node.is_some() || !widget.kind.has_total()) {
            return Err("This widget cannot show a total");
        }
        let right = widget.x.checked_add(widget.w);
        if widget.w < 2
            || right.is_none_or(|right| right > COLUMNS)
            || !(1..=12).contains(&widget.h)
            || widget.y > 1000
        {
            return Err("A widget is outside the grid");
        }
        for x in widget.x..widget.x + widget.w {
            for y in widget.y..widget.y + u16::from(widget.h) {
                if !cells.insert((x, y)) {
                    return Err("Two widgets cover the same place");
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum DashboardError {
    #[error("The dashboard was changed on another device")]
    ChangedElsewhere,
    #[error("{0}")]
    Invalid(&'static str),
}

#[derive(Clone)]
pub struct DashboardStore {
    db: Db,
    changes: watch::Sender<u64>,
}

impl DashboardStore {
    pub fn new(db: Db) -> DashboardStore {
        DashboardStore {
            db,
            changes: watch::Sender::new(0),
        }
    }

    pub async fn get(&self) -> Result<Dashboard> {
        self.db.call(|connection| read(connection)).await
    }

    /// Saves a layout that was made from `revision`.
    pub async fn save(&self, revision: u64, widgets: Vec<Widget>) -> Result<Dashboard> {
        check(&widgets).map_err(DashboardError::Invalid)?;
        let saved = self
            .db
            .call(move |connection| {
                let old = read(connection)?;
                if old.revision != revision {
                    return Err(DashboardError::ChangedElsewhere.into());
                }
                let new = Dashboard {
                    revision: revision + 1,
                    widgets: Some(widgets),
                };
                set_setting(connection, SETTING, &serde_json::to_vec(&new)?)?;
                Ok(new)
            })
            .await?;
        self.changes.send_modify(|count| *count += 1);
        Ok(saved)
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

fn read(connection: &rusqlite::Connection) -> Result<Dashboard> {
    let data = get_setting(connection, SETTING)?;
    let Some(data) = data else {
        return Ok(Dashboard::default());
    };
    Ok(serde_json::from_slice(&data).unwrap_or_else(|error| {
        // An error here would keep every page from working.
        tracing::error!("the saved dashboard cannot be read: {error}");
        Dashboard::default()
    }))
}
