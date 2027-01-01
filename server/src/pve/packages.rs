//! What a node says about its packages: what it installed, and what each version changed.

use serde::{Deserialize, Serialize};

use super::types::{Package, integer, perl_bool};
use super::{PveClient, PveError};

/// The first version that has the history, and that lists its updates to a token.
pub const HISTORY: &[u32] = &[9, 2, 31];

const MOST_ENTRIES: usize = 200;
const LONGEST_CHANGES: usize = 64 * 1024;
/// All the changelogs of one answer.
const LONGEST_LIST: usize = 4 * 1024 * 1024;
const LONGEST_LOG: usize = 1024 * 1024;
/// More than a whole Proxmox VE has, whatever the node sends.
const MOST_PACKAGES: usize = 5000;
/// Names, versions, errors and lines of the log, in characters.
const LONGEST_TEXT: usize = 2000;

/// Cuts one of the short texts of a node.
pub fn shorten(text: &mut String) {
    if let Some((end, _)) = text.char_indices().nth(LONGEST_TEXT) {
        text.truncate(end);
        text.push('…');
    }
}

fn shorten_all<'a>(texts: impl IntoIterator<Item = Option<&'a mut String>>) {
    texts.into_iter().flatten().for_each(shorten);
}

/// Cuts the list of the pending packages.
pub fn shorten_packages(packages: &mut Vec<Package>) {
    packages.truncate(MOST_PACKAGES);
    for one in packages {
        shorten_all([
            Some(&mut one.name),
            Some(&mut one.title),
            one.old.as_mut(),
            Some(&mut one.new),
            Some(&mut one.origin),
        ]);
    }
}

fn shorten_changed(packages: &mut Vec<Changed>) {
    packages.truncate(MOST_PACKAGES);
    for one in packages {
        shorten_all([
            Some(&mut one.name),
            Some(&mut one.action),
            one.old.as_mut(),
            one.new.as_mut(),
        ]);
    }
}

/// One run of apt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    #[serde(alias = "start-time", deserialize_with = "integer")]
    pub start: i64,
    /// Tells apart the ones that started in the same second.
    #[serde(default, alias = "start-index", deserialize_with = "integer")]
    pub index: i64,
    /// Missing when it is still running or was interrupted.
    #[serde(alias = "end-time")]
    pub end: Option<i64>,
    #[serde(default, deserialize_with = "perl_bool")]
    pub running: bool,
    pub error: Option<String>,
    #[serde(alias = "command-line")]
    pub command: Option<String>,
    #[serde(default)]
    pub packages: Vec<Changed>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    #[serde(alias = "package")]
    pub name: String,
    pub action: String,
    #[serde(alias = "old-version")]
    pub old: Option<String>,
    #[serde(alias = "new-version")]
    pub new: Option<String>,
}

/// What the changelog of a source says about some packages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changes {
    pub source: Option<String>,
    #[serde(default)]
    pub packages: Vec<Changed>,
    #[serde(default)]
    pub entries: Vec<ChangeEntry>,
    pub error: Option<String>,
    /// There was more.
    #[serde(default)]
    pub cut: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeEntry {
    pub version: String,
    pub date: Option<String>,
    pub urgency: Option<String>,
    #[serde(alias = "changes")]
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Output {
    pub text: String,
    /// The start is missing.
    pub cut: bool,
}

impl Changes {
    /// `all` is what the whole list can still take.
    fn shorten(&mut self, all: &mut usize) {
        shorten_changed(&mut self.packages);
        shorten_all([self.source.as_mut(), self.error.as_mut()]);
        let most = LONGEST_CHANGES.min(*all);
        let mut left = most;
        let mut kept = 0;
        while kept < self.entries.len() && kept < MOST_ENTRIES && left > 0 {
            let entry = &mut self.entries[kept];
            shorten_all([
                Some(&mut entry.version),
                entry.date.as_mut(),
                entry.urgency.as_mut(),
            ]);
            let text = &mut entry.text;
            if text.len() > left {
                text.truncate(text.floor_char_boundary(left));
                self.cut = true;
                left = 0;
            } else {
                left -= text.len();
            }
            kept += 1;
        }
        if kept < self.entries.len() {
            self.entries.truncate(kept);
            self.cut = true;
        }
        *all -= most - left;
    }
}

impl Output {
    /// The end says how it went, so the start is what goes.
    fn new(mut text: String) -> Output {
        if text.len() <= LONGEST_LOG {
            return Output { text, cut: false };
        }
        let from = text.ceil_char_boundary(text.len() - LONGEST_LOG);
        let line = text[from..].find('\n').map_or(from, |end| from + end + 1);
        text.drain(..line);
        Output { text, cut: true }
    }
}

impl PveClient {
    /// The newest first.
    pub async fn apt_history(&self, node: &str, limit: u32) -> Result<Vec<Transaction>, PveError> {
        let path = format!("/nodes/{node}/apt/history?limit={limit}");
        let mut list: Vec<Transaction> = self.get_slow(&path).await?;
        list.truncate(limit as usize);
        for run in &mut list {
            shorten_changed(&mut run.packages);
            shorten_all([run.error.as_mut(), run.command.as_mut()]);
        }
        Ok(list)
    }

    pub async fn transaction_changes(
        &self,
        node: &str,
        start: i64,
        index: u32,
    ) -> Result<Vec<Changes>, PveError> {
        let query = format!("start-time={start}&start-index={index}");
        self.changes(&format!("/nodes/{node}/apt/transaction-changelogs?{query}"))
            .await
    }

    /// What apt wrote.
    pub async fn transaction_log(
        &self,
        node: &str,
        start: i64,
        index: u32,
    ) -> Result<Output, PveError> {
        let query = format!("start-time={start}&start-index={index}&format=plain");
        let text: String = self
            .get_slow(&format!("/nodes/{node}/apt/termlog?{query}"))
            .await?;
        Ok(Output::new(text))
    }

    /// Downloads the lists of packages. Answers with the task. Only root can.
    pub async fn refresh_updates(&self, node: &str) -> Result<String, PveError> {
        self.ask(&format!("/nodes/{node}/apt/update"), &[]).await
    }

    /// What the pending updates change. Only root can.
    pub async fn pending_changes(&self, node: &str) -> Result<Vec<Changes>, PveError> {
        self.changes(&format!("/nodes/{node}/apt/update-changelogs"))
            .await
    }

    async fn changes(&self, path: &str) -> Result<Vec<Changes>, PveError> {
        let mut list: Vec<Changes> = self.get_slow(path).await?;
        list.truncate(MOST_PACKAGES);
        let mut left = LONGEST_LIST;
        list.iter_mut().for_each(|one| one.shorten(&mut left));
        Ok(list)
    }
}
