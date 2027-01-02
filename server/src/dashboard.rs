//! The layout of the dashboard, the same on every device.

use std::collections::HashSet;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::db::{Db, get_setting, set_setting};
use crate::nodes::is_group;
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
    /// Only the nodes of this group. Never together with `node`.
    #[serde(default)]
    pub group: Option<String>,
    pub range: Range,
    pub level: Level,
    /// How the values of a server are drawn.
    #[serde(default)]
    pub style: Style,
    /// What the widget of the busiest compares.
    #[serde(default)]
    pub metric: Metric,
    /// What the widget of a server leaves out.
    #[serde(default)]
    pub hidden: Vec<Part>,
    pub x: u8,
    pub y: u16,
    pub w: u8,
    pub h: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Everything about a server: state, CPU, RAM, network, disks.
    Server,
    Guests,
    /// The guests that use the most now.
    Busiest,
    Links,
    Updates,
    Tasks,
    Log,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// The page chooses by the room there is.
    #[default]
    Auto,
    Lines,
    Rings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Cpu,
    Memory,
    Network,
    Disks,
    Guests,
    Updates,
    Version,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    #[default]
    Cpu,
    Memory,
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
        if let Some(group) = &widget.group
            && (widget.node.is_some() || !is_group(group))
        {
            return Err("A widget has a group it cannot have");
        }
        let mut hidden = HashSet::new();
        if !widget.hidden.iter().all(|part| hidden.insert(part)) {
            return Err("A part is hidden twice");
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

    /// Takes away the widgets that show only this node.
    pub async fn remove_node(&self, id: i64) -> Result<()> {
        let changed = self.db.call(move |connection| {
            let old = read(connection)?;
            let Some(mut widgets) = old.widgets else {
                return Ok(false);
            };
            let before = widgets.len();
            widgets.retain(|widget| widget.node != Some(id));
            if widgets.len() == before {
                return Ok(false);
            }
            let new = Dashboard {
                revision: old.revision + 1,
                widgets: Some(rise(widgets)),
            };
            set_setting(connection, SETTING, &serde_json::to_vec(&new)?)?;
            Ok(true)
        });
        if changed.await? {
            self.changes.send_modify(|count| *count += 1);
        }
        Ok(())
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

/// Moves the widgets up into the rows that are free.
fn rise(mut widgets: Vec<Widget>) -> Vec<Widget> {
    widgets.sort_by_key(|widget| (widget.y, widget.x));
    let mut placed: Vec<Widget> = Vec::new();
    for mut widget in widgets {
        let above = placed
            .iter()
            .filter(|other| other.x < widget.x + widget.w && widget.x < other.x + other.w);
        widget.y = above
            .map(|other| other.y + u16::from(other.h))
            .max()
            .unwrap_or(0);
        placed.push(widget);
    }
    placed
}

fn read(connection: &rusqlite::Connection) -> Result<Dashboard> {
    let data = get_setting(connection, SETTING)?;
    let Some(data) = data else {
        return Ok(Dashboard::default());
    };
    let read = serde_json::from_slice(&data).and_then(|mut saved: Value| {
        let converted = has_old_kinds(&saved);
        if converted {
            let mut nodes = connection.prepare("SELECT id FROM nodes ORDER BY name, id");
            let nodes = nodes.as_mut().map(|nodes| {
                let ids = nodes.query_map([], |row| row.get(0));
                ids.map(|ids| ids.filter_map(Result::ok).collect::<Vec<i64>>())
            });
            replace_old_kinds(
                &mut saved,
                &nodes.ok().and_then(Result::ok).unwrap_or_default(),
            );
        }
        let mut read: Dashboard = serde_json::from_value(saved)?;
        if converted {
            read.widgets = read.widgets.map(rise);
        }
        Ok(read)
    });
    Ok(read.unwrap_or_else(|error| {
        // An error here would keep every page from working.
        tracing::error!("the saved dashboard cannot be read: {error}");
        Dashboard::default()
    }))
}

/// The widgets of 0.1, each with one measure for all the servers.
const OLD_KINDS: &[&str] = &["status", "cpu", "memory", "disk", "network"];

fn is_old(widget: &Value) -> bool {
    OLD_KINDS.iter().any(|kind| widget["kind"] == *kind)
}

fn has_old_kinds(saved: &Value) -> bool {
    let widgets = saved["widgets"].as_array();
    widgets.is_some_and(|widgets| widgets.iter().any(is_old))
}

/// Puts a widget for each server in the place of those with one measure. The others stay
/// as they are, below.
fn replace_old_kinds(saved: &mut Value, nodes: &[i64]) {
    let Some(widgets) = saved["widgets"].as_array_mut() else {
        return;
    };
    widgets.retain(|widget| !is_old(widget));
    let room = MOST_WIDGETS.saturating_sub(widgets.len());
    let nodes = &nodes[..nodes.len().min(room)];
    let (width, height) = if nodes.len() == 1 { (12, 3) } else { (6, 4) };
    let mut placed: Vec<Value> = nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let i = i as u64;
            json!({
                "id": format!("server-{node}"), "kind": "server", "title": "", "node": node,
                "range": "hour", "level": "warning",
                "x": i % 2 * 6, "y": i / 2 * height, "w": width, "h": height,
            })
        })
        .collect();
    let below = nodes.len().div_ceil(2) as u64 * height;
    for mut widget in widgets.drain(..) {
        widget["y"] = json!(widget["y"].as_u64().unwrap_or_default() + below);
        placed.push(widget);
    }
    *widgets = placed;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old(kind: &str, x: u8, y: u16, w: u8) -> Value {
        json!({ "id": format!("{kind}-{y}"), "kind": kind, "title": "", "node": null,
                "total": kind == "cpu", "range": "hour", "level": "warning",
                "x": x, "y": y, "w": w, "h": 3 })
    }

    fn places(saved: &Value) -> Vec<(String, u8, u16, u8)> {
        let widgets: Vec<Widget> = serde_json::from_value(saved["widgets"].clone()).unwrap();
        let widgets = rise(widgets);
        check(&widgets).unwrap();
        let places = widgets.into_iter();
        places.map(|one| (one.id, one.x, one.y, one.w)).collect()
    }

    #[test]
    fn old_widgets_become_one_for_each_server() {
        let mut saved = json!({ "revision": 4, "widgets": [
            old("status", 0, 0, 12), old("cpu", 0, 3, 6), old("log", 6, 3, 6),
            old("memory", 0, 6, 6), old("tasks", 0, 9, 12),
        ] });
        assert!(has_old_kinds(&saved));
        replace_old_kinds(&mut saved, &[3, 5, 8]);
        let place = |id: &str, x, y, w| (id.to_owned(), x, y, w);
        assert_eq!(
            places(&saved),
            [
                place("server-3", 0, 0, 6),
                place("server-5", 6, 0, 6),
                place("server-8", 0, 4, 6),
                place("log-3", 6, 4, 6),
                place("tasks-9", 0, 8, 12),
            ]
        );
        assert!(!has_old_kinds(&saved));
        assert_eq!(saved["revision"], 4);
    }

    #[test]
    fn one_server_takes_the_whole_width() {
        let mut saved = json!({ "revision": 1, "widgets": [old("disk", 0, 0, 4)] });
        replace_old_kinds(&mut saved, &[2]);
        assert_eq!(places(&saved), [("server-2".to_owned(), 0, 0, 12)]);
    }

    #[test]
    fn too_many_servers_still_give_a_good_layout() {
        let mut saved =
            json!({ "revision": 1, "widgets": [old("cpu", 0, 0, 4), old("log", 0, 3, 4)] });
        replace_old_kinds(&mut saved, &(1..100).collect::<Vec<_>>());
        assert_eq!(places(&saved).len(), MOST_WIDGETS);
    }

    #[tokio::test]
    async fn saved_layout_of_before_is_read() {
        let folder = tempfile::tempdir().unwrap();
        let db = Db::open(&folder.path().join("rookery.db")).unwrap();
        let layout =
            json!({ "revision": 2, "widgets": [old("cpu", 0, 0, 6), old("log", 6, 0, 6)] });
        let data = layout.to_string();
        db.call(move |connection| set_setting(connection, SETTING, data.as_bytes()))
            .await
            .unwrap();
        let read = DashboardStore::new(db).get().await.unwrap();
        assert_eq!((read.revision, read.widgets.unwrap().len()), (2, 1));
    }

    #[test]
    fn old_dashboard_has_no_group() {
        let saved = json!({ "id": "a", "kind": "log", "title": "", "node": null, "range": "hour",
                            "level": "warning", "x": 0, "y": 0, "w": 4, "h": 2 });
        let widget: Widget = serde_json::from_value(saved).unwrap();
        assert_eq!(widget.group, None);
    }
}
