//! The terminals where nodes install their updates.
//!
//! They belong to Rookery and not to a page: Proxmox stops the program of a terminal that
//! closes, even in the middle of a package. Pages come, look, type, and leave. With `tmux` on
//! the node the program does not even need Rookery.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout};
use tokio_tungstenite::tungstenite::{Bytes, Message as NodeMessage};

use crate::AppState;
use crate::agents::protocol::clean_output;
use crate::console::{self, frame, text};
use crate::nodes::NodeStore;
use crate::pve::{Console, FRAME, NodeSocket, PveClient, PveError};
use crate::updates::{NodeUpdates, Turn};

const TABLE: &str = "upgrades";
/// How much output a page that comes later can still see.
const KEPT: usize = 1024 * 1024;
/// How much a page gets at a time.
const PART: usize = 64 * 1024;
/// How long a terminal stays without pages and without output, in seconds. Only when the node
/// keeps the installation: otherwise it would stop half way.
const IDLE: i64 = 12 * 3600;
/// The shell of root is asked whether it is ready once it is quiet, and then again each time.
const GREETING: Duration = Duration::from_secs(1);
const QUIET: Duration = Duration::from_millis(300);
/// How much of what the shell wrote is shown when it does not answer.
const SHOWN: usize = 300;
const CLOSING: Duration = Duration::from_secs(2);
const READY: &str = "ready";
const PROGRAM: &str = "/usr/bin/pveupgrade";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Outcome {
    UpToDate,
    Remaining {
        count: usize,
    },
    ListsTooOld,
    /// It ended, and the node does not say what is left.
    Finished,
    /// The connection is lost, but the node goes on.
    Interrupted,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UpgradeState {
    pub started: i64,
    /// It is inside `tmux`, so it does not need this connection.
    pub kept: bool,
    /// Missing while it runs.
    pub outcome: Option<Outcome>,
}

/// What a restart must not forget.
#[derive(Serialize, Deserialize)]
struct Saved {
    started: i64,
    kept: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum UpgradeError {
    /// With the last things that the shell wrote.
    #[error("{0}")]
    NotStarted(String),
    #[error("The upgrade is no longer there")]
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    New,
    /// Only finds one again. It never starts anything.
    Return,
}

/// The only text that Rookery types in a shell. Apart from `mark`, it is always the same.
///
/// The mark is in two pieces, so the echo of this line is never taken for an answer. `sh` is
/// there because the shell of root can be another one, and because then no shell reads what a
/// user types. The options of `tmux` leave no trace of it on the screen.
pub fn line(mark: &str, way: Way) -> String {
    let (first, rest) = mark.split_at(mark.len() / 2);
    let say = |word: &str| format!("echo \"$M\"{rest}-{word}");
    let tmux = "tmux -u -L rookery";
    let has = format!("{tmux} has-session -t upgrade 2>/dev/null");
    let returning = match way {
        Way::New => String::new(),
        Way::Return => format!("if ! {has}; then {}; exit; fi; ", say("gone")),
    };
    let options = "set -g status off \\; set -g prefix None \\; set -g history-limit 50000 \\; \
                   set -g terminal-overrides \"*:smcup@:rmcup@\"";
    format!(
        " exec /bin/sh -c 'M={first}; export TERM=xterm-256color; \
         if ! command -v tmux >/dev/null; then {none}; exit; fi; {returning}{tmux_says}; \
         {tmux} -f /dev/null start-server \\; {options} \\; \
         new-session -A -s upgrade {PROGRAM}; \
         if {has}; then {left}; else {end}; fi'\n",
        none = say("none"),
        tmux_says = say("tmux"),
        left = say("left"),
        end = say("end"),
    )
}

/// Finds `MARK-word` followed by the end of a line.
struct MarkFinder {
    mark: Vec<u8>,
    held: Vec<u8>,
}

impl MarkFinder {
    fn new(mark: &str) -> MarkFinder {
        MarkFinder {
            mark: format!("{mark}-").into_bytes(),
            held: Vec::new(),
        }
    }

    /// What came before the mark, and its word with what followed. The start of a mark is
    /// held until the rest comes.
    fn push(&mut self, data: &[u8]) -> (Vec<u8>, Option<(String, Vec<u8>)>) {
        self.held.extend_from_slice(data);
        let mark = &self.mark;
        let at = (0..self.held.len()).find(|at| {
            let rest = &self.held[*at..];
            rest.starts_with(mark) || mark.starts_with(rest)
        });
        let Some(at) = at else {
            return (std::mem::take(&mut self.held), None);
        };
        let rest = self.held.split_off(at);
        let before = std::mem::replace(&mut self.held, rest);
        let Some(end) = self.held.iter().position(|byte| *byte == b'\n') else {
            return (before, None);
        };
        let after = self.held.split_off(end + 1);
        let word = &std::mem::take(&mut self.held)[self.mark.len()..];
        let word = String::from_utf8_lossy(word).trim().to_owned();
        (before, Some((word, after)))
    }
}

/// Finds where `pveupgrade` ends and its shell starts.
#[derive(Default)]
pub struct EndFinder {
    line: Vec<u8>,
    /// The line is too long to be one of the known ones.
    long: bool,
    returned: bool,
    escape: Escape,
    ending: Option<Outcome>,
}

#[derive(Default, PartialEq)]
enum Escape {
    #[default]
    No,
    Started,
    Control,
    Title,
}

const LONGEST_LINE: usize = 200;

impl EndFinder {
    pub fn push(&mut self, bytes: &[u8]) -> Option<Outcome> {
        bytes.iter().find_map(|byte| self.byte(*byte))
    }

    fn byte(&mut self, byte: u8) -> Option<Outcome> {
        match (&self.escape, byte) {
            (_, 0x1b) => self.escape = Escape::Started,
            (Escape::Started, b'[') => self.escape = Escape::Control,
            (Escape::Started, b']') => self.escape = Escape::Title,
            (Escape::Started, _) | (Escape::Control, 0x40..=0x7e) | (Escape::Title, 0x07) => {
                self.escape = Escape::No;
            }
            (Escape::Control | Escape::Title, _) => {}
            (Escape::No, b'\n') => {
                let line = std::mem::take(&mut self.line);
                let long = std::mem::take(&mut self.long);
                self.returned = false;
                return self.read(if long { b"?" } else { &line });
            }
            (Escape::No, b'\r') => self.returned = true,
            (Escape::No, _) => {
                // A progress bar writes over its own line.
                if std::mem::take(&mut self.returned) {
                    self.line.clear();
                    self.long = false;
                }
                if self.line.len() < LONGEST_LINE {
                    self.line.push(byte);
                } else {
                    self.long = true;
                }
            }
        }
        None
    }

    fn read(&mut self, line: &[u8]) -> Option<Outcome> {
        let line = String::from_utf8_lossy(line);
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        if line == "starting shell" {
            return self.ending.take();
        }
        let about_the_kernel = line
            == "Seems you installed a kernel update - Please consider rebooting"
            || line == "this node to activate the new kernel.";
        if !about_the_kernel {
            self.ending = ending(line);
        }
        None
    }
}

fn ending(line: &str) -> Option<Outcome> {
    match line {
        "Your System is up-to-date" => return Some(Outcome::UpToDate),
        "Your package database is out of date. Please update that first." => {
            return Some(Outcome::ListsTooOld);
        }
        _ => {}
    }
    let count = line.strip_prefix("System not fully up to date (found ")?;
    let count = count.strip_suffix(" new packages)")?.parse().ok()?;
    Some(Outcome::Remaining { count })
}

/// A program that has just started on the node.
pub struct Opened {
    socket: NodeSocket,
    first: Vec<u8>,
    ends: Ends,
}

/// How the end of the program is recognized.
enum Ends {
    /// Inside `tmux`.
    Mark(MarkFinder),
    /// Before the shell that Proxmox opens.
    Words(EndFinder),
}

enum Seen {
    Ended(Outcome),
    /// `tmux` ended, so the list of the node says how it went.
    Listed,
}

impl Ends {
    fn push(&mut self, data: &[u8]) -> (Vec<u8>, Option<Seen>) {
        match self {
            Ends::Words(finder) => (data.to_vec(), finder.push(data).map(Seen::Ended)),
            Ends::Mark(finder) => {
                let (before, found) = finder.push(data);
                let seen = found.map(|(word, _)| match word.as_str() {
                    "end" => Seen::Listed,
                    _ => Seen::Ended(Outcome::Interrupted),
                });
                (before, seen)
            }
        }
    }
}

/// Starts the program on the node, or finds it again. `root` is needed only until this ends.
/// `limit` is for the shell, which on a small node can be slow.
pub async fn open(
    root: &PveClient,
    node: &str,
    way: Way,
    limit: Duration,
) -> anyhow::Result<Opened> {
    let mark = hex::encode(crate::secrets::random::<8>()?);
    let Console {
        first, mut socket, ..
    } = root.open_login(node).await?;
    let mut wrote = first.to_vec();
    let started = timeout(limit, async {
        // Without a size, programs draw for a terminal of no columns.
        send(&mut socket, "1:80:24:").await?;
        let mut finder = MarkFinder::new(&mark);
        let mut quiet = if first.is_empty() { GREETING } else { QUIET };
        // What is typed before the shell is ready can be lost. So first comes a question that
        // does nothing, as many times as needed, and the line that starts the program once.
        let ready = format!(" echo {}\"\"{}-{READY}\n", &mark[..8], &mark[8..]);
        let mut data = loop {
            match timeout(quiet, receive(&mut socket)).await {
                Ok(data) => {
                    let data = data?;
                    wrote.extend_from_slice(&data);
                    if let (_, Some((_, after))) = finder.push(&data) {
                        break after;
                    }
                    quiet = quiet.max(QUIET);
                }
                Err(_) => {
                    send(&mut socket, &format!("0:{}:{ready}", ready.len())).await?;
                    quiet = GREETING;
                }
            }
        };
        let line = line(&mark, way);
        send(&mut socket, &format!("0:{}:{line}", line.len())).await?;
        loop {
            while let (_, Some((word, after))) = finder.push(&data) {
                // The other questions are answered too.
                if word != READY {
                    return Some((word, after));
                }
                data = after;
            }
            data = receive(&mut socket).await?.to_vec();
            wrote.extend_from_slice(&data);
        }
    });
    let (word, first) = match started.await {
        Ok(Some(found)) => found,
        _ => {
            close(&mut socket).await;
            return Err(UpgradeError::NotStarted(last_words(&wrote)).into());
        }
    };
    if word == "tmux" {
        return Ok(Opened {
            socket,
            first,
            ends: Ends::Mark(MarkFinder::new(&mark)),
        });
    }
    close(&mut socket).await;
    if way == Way::Return {
        return Err(UpgradeError::Gone.into());
    }
    let Console { first, socket, .. } = root.open_upgrade(node).await?;
    Ok(Opened {
        socket,
        first: first.to_vec(),
        ends: Ends::Words(EndFinder::default()),
    })
}

/// The end of what a shell wrote, for whoever has to understand why it did not answer.
fn last_words(wrote: &[u8]) -> String {
    let text = clean_output(&String::from_utf8_lossy(wrote));
    let text = text.trim();
    let skip = text.chars().count().saturating_sub(SHOWN);
    text.chars().skip(skip).collect()
}

async fn send(socket: &mut NodeSocket, data: &str) -> Option<()> {
    let data = Bytes::copy_from_slice(data.as_bytes());
    socket.send(NodeMessage::Binary(data)).await.ok()
}

async fn receive(socket: &mut NodeSocket) -> Option<Bytes> {
    loop {
        match socket.next().await?.ok()? {
            message @ (NodeMessage::Binary(_) | NodeMessage::Text(_)) => {
                return Some(message.into_data());
            }
            NodeMessage::Close(_) => return None,
            _ => {}
        }
    }
}

async fn close(socket: &mut NodeSocket) {
    let _ = timeout(CLOSING, socket.close(None)).await;
}

/// The latest output, for the pages that come later.
#[derive(Default)]
struct Output {
    /// How much was written before `data`.
    start: u64,
    data: Vec<u8>,
}

impl Output {
    fn push(&mut self, data: &[u8]) {
        self.data.extend_from_slice(data);
        // Not at every piece: each cut moves everything.
        if self.data.len() > KEPT + PART {
            let from = self.data.len() - KEPT;
            let line = self.data[from..].iter().position(|byte| *byte == b'\n');
            let cut = line.map_or(from, |end| from + end + 1);
            self.data.drain(..cut);
            self.start += cut as u64;
        }
    }

    /// The next part from a place, or nothing if the place is gone.
    fn from(&self, place: u64) -> Option<&[u8]> {
        let from = place.checked_sub(self.start)? as usize;
        let part = self.data.get(from..)?;
        Some(&part[..part.len().min(PART)])
    }
}

struct Terminal {
    kept: bool,
    output: Mutex<Output>,
    /// It changes with the output, and with the end.
    news: watch::Sender<Option<Outcome>>,
    typed: mpsc::Sender<Bytes>,
    pages: AtomicUsize,
    /// The logins of Rookery that gave the password of root.
    allowed: Mutex<HashSet<Vec<u8>>>,
}

struct Slot {
    state: UpgradeState,
    /// Missing after a restart.
    terminal: Option<Arc<Terminal>>,
}

/// The last upgrade of each node.
#[derive(Clone, Default)]
pub struct Upgrades(Arc<Mutex<HashMap<i64, Slot>>>);

/// A page can look at an upgrade.
pub struct Attached(Arc<Terminal>);

impl Upgrades {
    /// What was running when Rookery stopped.
    pub async fn load(store: &NodeStore) -> anyhow::Result<Upgrades> {
        let upgrades = Upgrades::default();
        for node in store.list().await? {
            let saved: Option<Saved> = store.load_last(TABLE, node.id).await?;
            let Some(Saved { started, kept }) = saved else {
                continue;
            };
            if !kept {
                store.save_last::<Saved>(TABLE, node.id, None).await?;
            }
            let outcome = Some(if kept {
                Outcome::Interrupted
            } else {
                Outcome::Unknown
            });
            let state = UpgradeState {
                started,
                kept,
                outcome,
            };
            let slot = Slot {
                state,
                terminal: None,
            };
            lock(&upgrades.0).insert(node.id, slot);
        }
        Ok(upgrades)
    }

    /// `booted` is when the node started: `tmux` does not survive that.
    pub fn state(
        &self,
        store: &NodeStore,
        node_id: i64,
        booted: Option<i64>,
    ) -> Option<UpgradeState> {
        let mut slots = lock(&self.0);
        let slot = slots.get_mut(&node_id)?;
        let lost = slot.state.outcome == Some(Outcome::Interrupted)
            && booted.is_some_and(|booted| booted > slot.state.started);
        if lost {
            slot.state.outcome = Some(Outcome::Unknown);
            // Another start of Rookery must not find it again.
            let store = store.clone();
            tokio::spawn(async move {
                if let Err(error) = store.save_last::<Saved>(TABLE, node_id, None).await {
                    tracing::error!("server {node_id}: cannot forget its upgrade: {error:#}");
                }
            });
        }
        Some(slot.state.clone())
    }

    pub fn is_running(&self, node_id: i64) -> bool {
        let slots = lock(&self.0);
        let slot = slots.get(&node_id);
        slot.is_some_and(|slot| slot.state.outcome.is_none())
    }

    /// Lets a login see the terminal of an upgrade that runs or has ended.
    pub fn allow(&self, node_id: i64, session: Vec<u8>) -> bool {
        let slots = lock(&self.0);
        let slot = slots.get(&node_id);
        let Some(terminal) = slot.and_then(|slot| slot.terminal.as_ref()) else {
            return false;
        };
        lock(&terminal.allowed).insert(session);
        true
    }

    /// Nothing if there is no terminal, and an error if another login has it.
    pub fn attach(&self, node_id: i64, session: &[u8]) -> Option<Result<Attached, ()>> {
        let terminal = lock(&self.0).get(&node_id)?.terminal.clone()?;
        let allowed = lock(&terminal.allowed).contains(session);
        Some(if allowed {
            Ok(Attached(terminal))
        } else {
            Err(())
        })
    }

    pub fn remove_node(&self, node_id: i64) {
        lock(&self.0).remove(&node_id);
    }

    /// Forgets one that is no longer on the node.
    pub async fn forget(&self, state: &AppState, node_id: i64) {
        self.end(state, node_id, Outcome::Unknown).await;
    }

    /// Follows an upgrade to its end. The connection stays here, whatever the pages do.
    pub async fn start(
        &self,
        state: &AppState,
        node_id: i64,
        session: Vec<u8>,
        opened: Opened,
        turn: Turn,
    ) -> bool {
        let kept = matches!(opened.ends, Ends::Mark(_));
        // One that was found again keeps its first start.
        let before = lock(&self.0).get(&node_id).map(|slot| slot.state.clone());
        let before = before.filter(|before| before.outcome == Some(Outcome::Interrupted) && kept);
        let started = before.map_or_else(|| state.clock.now(), |before| before.started);
        let (typed, from_pages) = mpsc::channel(64);
        let terminal = Arc::new(Terminal {
            kept,
            output: Mutex::default(),
            news: watch::Sender::new(None),
            typed,
            pages: AtomicUsize::new(0),
            allowed: Mutex::new(HashSet::from([session])),
        });
        let slot = Slot {
            state: UpgradeState {
                started,
                kept,
                outcome: None,
            },
            terminal: Some(terminal.clone()),
        };
        lock(&self.0).insert(node_id, slot);
        let saved = Saved { started, kept };
        let saving = state.nodes.save_last(TABLE, node_id, Some(&saved)).await;
        if let Err(error) = saving {
            tracing::error!("server {node_id}: cannot save its upgrade: {error:#}");
        }
        state.poller.touch_updates();
        let state = state.clone();
        tokio::spawn(async move {
            let seen = follow(&state, &terminal, opened, from_pages).await;
            let outcome = outcome(&state, node_id, seen).await;
            tracing::info!("server {node_id}: the upgrade ended: {outcome:?}");
            state.upgrades.end(&state, node_id, outcome.clone()).await;
            terminal.news.send_replace(Some(outcome));
            drop(turn);
        });
        kept
    }

    async fn end(&self, state: &AppState, node_id: i64, outcome: Outcome) {
        if outcome != Outcome::Interrupted
            && let Err(error) = state.nodes.save_last::<Saved>(TABLE, node_id, None).await
        {
            tracing::error!("server {node_id}: cannot forget its upgrade: {error:#}");
        }
        if let Some(slot) = lock(&self.0).get_mut(&node_id) {
            slot.state.outcome = Some(outcome);
        }
        state.poller.touch_updates();
    }

    /// Waits for the ones that would stop with Rookery, but not longer than `limit`.
    pub async fn wait(&self, limit: Duration) {
        let running = || {
            let slots = lock(&self.0);
            let mut slots = slots.values();
            slots.any(|slot| slot.state.outcome.is_none() && !slot.state.kept)
        };
        if !running() {
            return;
        }
        tracing::warn!("a server installs updates. Rookery waits before it stops");
        let ended = timeout(limit, async {
            while running() {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        });
        if ended.await.is_err() {
            tracing::warn!("the installation of updates stops with Rookery");
        }
    }
}

/// Carries the output to `terminal`, and what the pages type to the node.
async fn follow(
    state: &AppState,
    terminal: &Terminal,
    opened: Opened,
    mut typed: mpsc::Receiver<Bytes>,
) -> Seen {
    let Opened {
        socket,
        first,
        mut ends,
    } = opened;
    let lost = Seen::Ended(if terminal.kept {
        Outcome::Interrupted
    } else {
        Outcome::Unknown
    });
    let (mut to_node, mut from_node) = socket.split();
    let every = state.config.timing.keep_alive;
    let mut ticks = interval_at(Instant::now() + every, every);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut active = state.clock.now();
    let mut data = Bytes::from(first);
    let seen = loop {
        if !data.is_empty() {
            active = state.clock.now();
            let (shown, seen) = ends.push(&data);
            lock(&terminal.output).push(&shown);
            terminal.news.send_replace(None);
            if let Some(seen) = seen {
                break seen;
            }
            data = Bytes::new();
        }
        tokio::select! {
            message = from_node.next() => match message {
                Some(Ok(message @ (NodeMessage::Binary(_) | NodeMessage::Text(_)))) => {
                    data = message.into_data();
                }
                Some(Ok(NodeMessage::Close(_)) | Err(_)) | None => break lost,
                Some(Ok(_)) => {}
            },
            Some(keys) = typed.recv() => {
                if to_node.send(NodeMessage::Binary(keys)).await.is_err() {
                    break lost;
                }
            }
            // Proxmox closes a terminal that is silent for long.
            _ = ticks.tick() => {
                let now = state.clock.now();
                if terminal.pages.load(Ordering::Relaxed) > 0 {
                    active = now;
                }
                let alive = NodeMessage::Binary(Bytes::from_static(b"2"));
                if (terminal.kept && now - active > IDLE) || to_node.send(alive).await.is_err() {
                    break lost;
                }
            }
        }
    };
    let _ = timeout(CLOSING, async {
        let _ = to_node.send(NodeMessage::Close(None)).await;
        let _ = to_node.close().await;
    })
    .await;
    seen
}

/// Reads the updates again, which say how it went.
async fn outcome(state: &AppState, node_id: i64, seen: Seen) -> Outcome {
    if let Seen::Ended(Outcome::Interrupted) = seen {
        return Outcome::Interrupted;
    }
    // What root read before is no longer true.
    state.poller.forget_list(node_id);
    let read = async {
        let client = state.poller.client(node_id).await?;
        let node = state.poller.online_node(node_id)?;
        let now = state.clock.now();
        let updates = NodeUpdates::read(&client, node_id, &node, now).await;
        let updates = updates.inspect_err(|error: &PveError| {
            tracing::warn!("server {node_id}: cannot read its updates again: {error}");
        });
        let updates = updates.ok()?;
        let count = (!updates.list_needs_root).then_some(updates.packages.len());
        state.poller.record_updates(updates).await;
        count
    };
    let count = read.await;
    match (seen, count) {
        (Seen::Ended(outcome), _) => outcome,
        (Seen::Listed, None) => Outcome::Finished,
        (Seen::Listed, Some(0)) => Outcome::UpToDate,
        (Seen::Listed, Some(count)) => Outcome::Remaining { count },
    }
}

/// Shows an upgrade to a page, until one of the two ends.
pub async fn show(state: AppState, session: Vec<u8>, page: Attached, browser: WebSocket) {
    let terminal = page.0;
    terminal.pages.fetch_add(1, Ordering::Relaxed);
    let (mut to_browser, mut from_browser) = browser.split();
    let heard = AtomicBool::new(true);
    let typing = async {
        while let Some(Ok(message)) = from_browser.next().await {
            heard.store(true, Ordering::Relaxed);
            let keys = match message {
                message @ (Message::Binary(_) | Message::Text(_)) => message.into_data(),
                Message::Close(_) => return,
                _ => continue,
            };
            // One message is one whole instruction: two pages must not mix theirs.
            if keys.len() > FRAME || terminal.typed.send(keys).await.is_err() {
                return;
            }
        }
    };
    let every = state.config.timing.keep_alive;
    let reason = tokio::select! {
        _ = write(&terminal, &mut to_browser, every) => "ended",
        () = typing => "ended",
        reason = console::watch(&state, session, &heard) => reason,
    };
    terminal.pages.fetch_sub(1, Ordering::Relaxed);
    let closing = async {
        let _ = to_browser.send(Message::Close(frame(reason))).await;
        while let Some(Ok(_)) = from_browser.next().await {}
    };
    let _ = timeout(CLOSING, closing).await;
}

/// Ends after the outcome, or when the page is too slow to follow. The node never waits.
async fn write(
    terminal: &Terminal,
    browser: &mut SplitSink<WebSocket, Message>,
    every: Duration,
) -> Option<()> {
    let hello = json!({ "screen": "terminal", "kept": terminal.kept });
    browser.send(text(&hello)).await.ok()?;
    let mut news = terminal.news.subscribe();
    let mut pings = interval_at(Instant::now() + every, every);
    pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut place = lock(&terminal.output).start;
    loop {
        let outcome = news.borrow_and_update().clone();
        loop {
            let part = {
                let output = lock(&terminal.output);
                Bytes::copy_from_slice(output.from(place)?)
            };
            if part.is_empty() {
                break;
            }
            place += part.len() as u64;
            browser.send(Message::Binary(part)).await.ok()?;
        }
        if let Some(outcome) = outcome {
            let end = json!({ "outcome": outcome });
            return browser.send(text(&end)).await.ok();
        }
        tokio::select! {
            changed = news.changed() => changed.ok()?,
            _ = pings.tick() => browser.send(Message::Ping(Bytes::new())).await.ok()?,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHELL: &str = "\r\nstarting shell\r\nroot@node-a:~# ";
    const KERNEL: &str = "\r\n\r\nSeems you installed a kernel update - Please consider rebooting\r\n\
                          this node to activate the new kernel.\r\n";

    fn find(pieces: &[&[u8]]) -> Option<Outcome> {
        let mut finder = EndFinder::default();
        pieces.iter().find_map(|piece| finder.push(piece))
    }

    #[test]
    fn endings_are_found_wherever_they_are_cut() {
        let remaining = Outcome::Remaining { count: 3 };
        let old = "\r\nYour package database is out of date. Please update that first.\r\n";
        for (text, outcome) in [
            (
                "\r\nYour System is up-to-date\r\n".to_owned(),
                Outcome::UpToDate,
            ),
            (
                format!("\r\n\x1b[1mYour System\x1b[0m is up-to-date\r\n{KERNEL}"),
                Outcome::UpToDate,
            ),
            (
                "50%\rdone\nSystem not fully up to date (found 3 new packages)\n".to_owned(),
                remaining,
            ),
            (old.to_owned(), Outcome::ListsTooOld),
        ] {
            let text = format!("Setting up bash ...\r\n{text}{SHELL}");
            for cut in 0..=text.len() {
                let (a, b) = text.as_bytes().split_at(cut);
                assert_eq!(find(&[a, b]).as_ref(), Some(&outcome), "{text:?} at {cut}");
            }
        }
    }

    #[test]
    fn one_sentence_alone_is_no_end() {
        for text in [
            "starting shell\r\n",
            "Your System is up-to-date\r\n",
            "Your System is up-to-date\r\nSetting up bash ...\r\nstarting shell\r\n",
            "He said: Your System is up-to-date\r\nstarting shell\r\n",
            "Your System is up-to-date\r\nstarting shell", // Not yet a whole line.
            "System not fully up to date (found many new packages)\r\nstarting shell\r\n",
        ] {
            assert_eq!(find(&[text.as_bytes()]), None, "{text:?}");
        }
    }

    #[test]
    fn long_line_takes_no_memory() {
        let mut finder = EndFinder::default();
        assert_eq!(finder.push(&vec![b'x'; 1024 * 1024]), None);
        assert!(finder.line.capacity() <= 2 * LONGEST_LINE);
        assert_eq!(
            finder.push(b"\nYour System is up-to-date\nstarting shell\n"),
            Some(Outcome::UpToDate)
        );
    }

    #[test]
    fn mark_is_found_and_never_shown() {
        let text = b"output abc\r\n[exited]\r\nabcdef-end\r\nrest";
        for cut in 0..=text.len() {
            let mut finder = MarkFinder::new("abcdef");
            let (mut shown, mut found) = finder.push(&text[..cut]);
            if found.is_none() {
                let (more, word) = finder.push(&text[cut..]);
                shown.extend(more);
                found = word;
            }
            assert_eq!(shown, b"output abc\r\n[exited]\r\n", "at {cut}");
            assert_eq!(found.unwrap().0, "end");
        }
    }

    #[test]
    fn line_never_has_the_mark_whole() {
        for way in [Way::New, Way::Return] {
            let line = line("0123456789abcdef", way);
            assert!(!line.contains("0123456789abcdef"));
            assert_eq!(line.matches('\n').count(), 1);
            assert_eq!(line.matches('\'').count(), 2);
            assert!(line.len() < 1024, "{}", line.len());
        }
        assert!(!line("0123456789abcdef", Way::New).contains("gone"));
    }

    #[test]
    fn output_keeps_the_end() {
        let mut output = Output::default();
        for number in 0..200_000 {
            output.push(format!("line {number}\n").as_bytes());
        }
        assert!(output.data.len() <= KEPT + PART);
        assert!(output.data.starts_with(b"line "));
        assert_eq!(output.from(0), None);
        let end = output.start + output.data.len() as u64;
        assert_eq!(output.from(end), Some(&[][..]));
        assert!(output.from(end - 5).unwrap().ends_with(b"99\n"));
    }
}
