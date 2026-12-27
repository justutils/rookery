//! Choices for the whole of Rookery.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::db::{Db, get_setting, set_setting};

const SETTING: &str = "settings";

/// What to do when a guest is started and its node is off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeOff {
    #[default]
    Ask,
    Automatic,
    Never,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub node_off: NodeOff,
}

#[derive(Clone)]
pub struct SettingsStore {
    db: Db,
    changes: watch::Sender<u64>,
}

impl SettingsStore {
    pub fn new(db: Db) -> SettingsStore {
        SettingsStore {
            db,
            changes: watch::Sender::new(0),
        }
    }

    pub async fn get(&self) -> Result<Settings> {
        let read = |connection: &mut rusqlite::Connection| {
            let Some(text) = get_setting(connection, SETTING)? else {
                return Ok(Settings::default());
            };
            Ok(serde_json::from_slice(&text)?)
        };
        self.db.call(read).await
    }

    pub async fn save(&self, settings: Settings) -> Result<()> {
        let text = serde_json::to_vec(&settings)?;
        self.db
            .call(move |connection| set_setting(connection, SETTING, &text))
            .await?;
        self.changes.send_modify(|count| *count += 1);
        Ok(())
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}
