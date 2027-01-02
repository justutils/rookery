//! Actions on guests. Each is sent once and followed to its end.

mod many;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use axum::http::Method;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, watch};
use tokio::task::AbortHandle;

use crate::AppState;
use crate::agents::Place;
use crate::agents::protocol::UpdateResult;
use crate::clock::Clock;
use crate::create::{Grow, NewClone, NewContainer, NewVm, Wrong};
use crate::db::Db;
use crate::guest_disks::{NewDisk, disks, free_name, new_disk};
use crate::guests::GuestView;
use crate::power::{self, PowerError};
use crate::pve::{
    GuestCommand, GuestId, GuestKind, NOT_CONNECTED, Outcome, PveClient, PveError, Raw, RawError,
    TaskState, is_snapshot_name,
};
use crate::root::{Proof, RootError};
use crate::settings::NodeOff;
use crate::state::View;
pub use many::{Accepted, Held, LeftOut, Others, Skipped, Wanted, many};

/// Seconds allowed for a node to turn on.
const NODE_LIMIT: i64 = 300;
/// How long an ended job stays in the list.
const KEEP: i64 = 24 * 3600;
/// A task is followed closely at first, then five times more slowly.
const QUICK_LOOKS: u32 = 30;
/// Seconds without an answer about a running action before Rookery gives up. A server can take
/// some minutes to reboot.
const MOST_SILENCE: i64 = 900;
/// Answers in a row that do not know the task.
const MOST_ERRORS: u32 = 3;
/// Seconds in which an agent can take an update. After them it starts nothing.
const TAKE_LIMIT: i64 = 300;
/// Seconds without a word of an agent that installs.
const INSTALL_SILENCE: i64 = 1800;
/// For the last look at the guests, before an action ends.
const READING_LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Start,
    Shutdown,
    Stop,
    Reboot,
    Reset,
    Pause,
    Resume,
    Hibernate,
    SnapshotCreate,
    SnapshotRollback,
    SnapshotDelete,
    Create,
    Clone,
    Delete,
    DiskAdd,
    DiskGrow,
    Update,
}

/// What the agent of a guest has to install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    pub source: String,
    /// The snapshot made before it.
    pub snapshot: Option<String>,
    /// Since when the agent can take it.
    asked_at: Option<i64>,
    /// When the agent took it. It is never given again.
    given_at: Option<i64>,
    /// The last word of the agent.
    heard_at: Option<i64>,
    /// How many times the agent wrote, so the pages know when to read again.
    parts: u32,
    /// New configuration files next to the present ones, which were kept.
    pub kept: Vec<String>,
}

/// What is still to do once a VM has been cloned. It is saved, so it holds nothing secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Left {
    Settings(Vec<(String, String)>),
    Grow(Grow),
    Start,
}

impl Left {
    /// The guest is there even if this step failed.
    fn judge(&self, end: End) -> End {
        let reason = match self {
            Left::Settings(_) => Reason::SettingsLeft,
            Left::Grow(_) => Reason::DiskLeft,
            Left::Start => Reason::StartLeft,
        };
        match end {
            End(JobOutcome::Failed, _, message) => End(JobOutcome::Warning, Some(reason), message),
            end => end,
        }
    }
}

impl From<GuestCommand> for Action {
    fn from(command: GuestCommand) -> Action {
        match command {
            GuestCommand::Start => Action::Start,
            GuestCommand::Shutdown => Action::Shutdown,
            GuestCommand::Stop => Action::Stop,
            GuestCommand::Reboot => Action::Reboot,
            GuestCommand::Reset => Action::Reset,
            GuestCommand::Pause => Action::Pause,
            GuestCommand::Resume => Action::Resume,
            GuestCommand::Hibernate => Action::Hibernate,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    WaitingForNode,
    WaitingForAgent,
    Sending,
    Running,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOutcome {
    Ok,
    Warning,
    Failed,
    /// Nobody can tell. The present state of the guest is what counts.
    Unknown,
}

/// Why a job ended, when Proxmox did not say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NodeTimeout,
    /// Rookery stopped while it was sending.
    Interrupted,
    /// Proxmox did not answer to the request.
    NoAnswer,
    TaskForgotten,
    GuestGone,
    /// It was off, so nothing was sent.
    NodeOff,
    /// It went off during the action and did not come back.
    NodeLost,
    /// The clone is there, but this step after it failed and the next ones were not done.
    SettingsLeft,
    DiskLeft,
    StartLeft,
    /// Without it nothing was installed.
    SnapshotFailed,
    /// The agent did not come for the update, so it was taken back.
    AgentSilent,
    /// The agent took the update and was not heard any more.
    AgentLost,
    /// Rookery started again before the agent took the update.
    Withdrawn,
    /// The guest was turned off after the agent took the update.
    GuestStopped,
    /// The guest or its agent stopped in the middle.
    UpdateInterrupted,
    NotVerified,
    /// The guest no longer gives DNS or DHCP as before.
    ServiceMissing,
    /// The guest itself refused.
    NotAllowed,
    FilesKept,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: i64,
    pub node_id: i64,
    pub vmid: u32,
    pub kind: GuestKind,
    pub guest_name: String,
    pub action: Action,
    /// The name of a snapshot or of a disk. Empty for the rest.
    pub detail: String,
    pub step: Step,
    pub upid: Option<String>,
    pub started: i64,
    pub ended: Option<i64>,
    pub outcome: Option<JobOutcome>,
    pub reason: Option<Reason>,
    /// What Proxmox wrote.
    pub message: String,
    #[serde(default)]
    pub left: Vec<Left>,
    /// The step after the clone that was sent last.
    #[serde(default)]
    pub doing: Option<Left>,
    #[serde(default)]
    pub update: Option<Update>,
    /// Its task is also of other guests.
    #[serde(default)]
    pub together: bool,
}

impl Job {
    /// Whether an agent took this update.
    fn is_given(&self) -> bool {
        let update = self.update.as_ref();
        update.is_some_and(|update| update.given_at.is_some())
    }

    /// A forced stop ends a shutdown that waits, and a guest that hangs in an update.
    fn gives_way_to_stop(&self) -> bool {
        self.action == Action::Shutdown || self.is_given()
    }
}

/// How a job ends.
#[derive(Clone)]
struct End(JobOutcome, Option<Reason>, String);

impl End {
    fn failed(message: impl ToString) -> End {
        End(JobOutcome::Failed, None, message.to_string())
    }

    fn write(self, job: &mut Job, now: i64) {
        job.step = Step::Done;
        job.ended = Some(now);
        job.outcome = Some(self.0);
        job.reason = self.1;
        job.message = self.2;
    }
}

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("Another action on this guest is not finished")]
    Busy(Action),
    #[error("This guest is already running")]
    AlreadyRunning,
    #[error("This guest is not running")]
    NotRunning,
    #[error("This VM is paused")]
    Paused,
    #[error("This VM is not paused")]
    NotPaused,
    #[error("Only a VM can do this")]
    OnlyForVms,
    #[error("This node needs Proxmox VE 9.0.13 or later")]
    NoBulkActions,
    #[error("The token of this server lacks {0}")]
    Lacks(&'static str),
    #[error("The server is not on")]
    NodeOff,
    #[error("This snapshot name is not valid")]
    SnapshotName,
    #[error("This action does not exist any more")]
    NotFound,
    #[error("Another guest of this server has this ID")]
    IdTaken,
    /// Proxmox keeps this ID for itself, and says why.
    #[error("{0}")]
    IdRefused(String),
    #[error("This guest is running")]
    Running,
    #[error("The name is not the one of this guest")]
    OtherName,
    #[error("Another guest has taken the place of this one")]
    Replaced,
    #[error("This configuration was changed elsewhere")]
    ConfigChanged,
    #[error("This guest does not let Rookery install these updates")]
    UpdateNotAllowed,
    #[error("A field is not valid: {0:?}")]
    Invalid(Wrong),
}

/// A job as it is asked for.
struct Asked<'a> {
    guest: GuestId,
    name: &'a str,
    action: Action,
    detail: &'a str,
    step: Step,
    left: Vec<Left>,
    update: Option<Update>,
    together: bool,
}

impl<'a> Asked<'a> {
    fn new(guest: &'a GuestView, action: Action) -> Asked<'a> {
        Asked {
            guest: guest.status.id(),
            name: &guest.status.name,
            action,
            detail: "",
            step: Step::Sending,
            left: Vec::new(),
            update: None,
            together: false,
        }
    }
}

#[derive(Clone)]
pub struct Jobs {
    db: Db,
    clock: Arc<dyn Clock>,
    jobs: Arc<Mutex<BTreeMap<i64, Job>>>,
    tasks: Arc<Mutex<HashMap<i64, AbortHandle>>>,
    /// Held while a new job is accepted, so two cannot be at the same time.
    accepting: Arc<AsyncMutex<()>>,
    /// Held while a job changes: an agent and the task of its job can speak together.
    changing: Arc<AsyncMutex<()>>,
    changes: watch::Sender<u64>,
}

impl Jobs {
    pub fn new(db: Db, clock: Arc<dyn Clock>) -> Jobs {
        Jobs {
            db,
            clock,
            jobs: Arc::default(),
            tasks: Arc::default(),
            accepting: Arc::default(),
            changing: Arc::default(),
            changes: watch::Sender::new(0),
        }
    }

    /// The running ones, and those that ended in the last day.
    pub fn snapshot(&self) -> Vec<Job> {
        lock(&self.jobs).values().cloned().collect()
    }

    pub fn get(&self, id: i64) -> Result<Job, JobError> {
        lock(&self.jobs).get(&id).cloned().ok_or(JobError::NotFound)
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Takes an ended job out of the list.
    pub async fn dismiss(&self, id: i64) -> Result<()> {
        let job = self.get(id)?;
        if job.step != Step::Done {
            return Err(JobError::Busy(job.action).into());
        }
        self.forget(vec![id]).await
    }

    /// The database has already dropped the jobs of a removed node.
    pub fn remove_node(&self, node_id: i64) {
        let mut gone = Vec::new();
        lock(&self.jobs).retain(|id, job| {
            let keep = job.node_id != node_id;
            if !keep {
                gone.push(*id);
            }
            keep
        });
        for id in gone {
            if let Some(task) = lock(&self.tasks).remove(&id) {
                task.abort();
            }
        }
        self.tell();
    }

    pub fn stop(&self) {
        for (_, task) in lock(&self.tasks).drain() {
            task.abort();
        }
    }

    /// Goes on with what was running when Rookery stopped. Nothing is sent again.
    pub async fn resume(&self, state: &AppState) -> Result<()> {
        let rows = self.db.call(|connection| {
            let mut statement = connection.prepare("SELECT data FROM jobs")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        });
        let saved = rows.await?;
        let saved = saved
            .iter()
            .filter_map(|text| serde_json::from_str(text).ok());
        let saved: Vec<Job> = saved.collect();
        *lock(&self.jobs) = saved.iter().map(|job| (job.id, job.clone())).collect();
        self.forget_old().await?;
        self.resume_many(state, &saved);
        for job in saved.into_iter().filter(|job| job.step != Step::Done) {
            if job.action == Action::Update && !job.is_given() {
                // This can also be an old database, back with a rollback of the guest that hosts
                // Rookery. Going on would install again what the user has just undone.
                let end = End(JobOutcome::Failed, Some(Reason::Withdrawn), String::new());
                self.end(job.id, end).await?;
            } else if job.step == Step::Sending {
                // Nobody knows if Proxmox got it. Sending it again could undo what came after.
                let end = End(
                    JobOutcome::Unknown,
                    Some(Reason::Interrupted),
                    String::new(),
                );
                self.end(job.id, end).await?;
            } else if !job.together {
                self.spawn(state, job.id, None);
            }
        }
        self.tell();
        Ok(())
    }

    /// Accepts a job if the guest is free. `may` says which running action does not matter.
    async fn accept(
        &self,
        node_id: i64,
        asked: Asked<'_>,
        may: impl Fn(&Job) -> bool,
    ) -> Result<Job> {
        let _accepting = self.accepting.lock().await;
        self.forget_old().await?;
        if let Some(running) = self.running_on(node_id, asked.guest.vmid, may) {
            return Err(JobError::Busy(running).into());
        }
        self.insert(node_id, asked).await
    }

    /// What is being done to a guest, without what `may` says that does not matter.
    fn running_on(&self, node_id: i64, vmid: u32, may: impl Fn(&Job) -> bool) -> Option<Action> {
        lock(&self.jobs).values().find_map(|job| {
            let same = job.node_id == node_id && job.vmid == vmid;
            (same && job.step != Step::Done && !may(job)).then_some(job.action)
        })
    }

    /// The caller holds `accepting`.
    async fn insert(&self, node_id: i64, asked: Asked<'_>) -> Result<Job> {
        let GuestId { kind, vmid } = asked.guest;
        let mut job = Job {
            id: 0,
            node_id,
            vmid,
            kind,
            guest_name: asked.name.to_owned(),
            action: asked.action,
            detail: asked.detail.to_owned(),
            step: asked.step,
            upid: None,
            started: self.clock.now(),
            ended: None,
            outcome: None,
            reason: None,
            message: String::new(),
            left: asked.left,
            doing: None,
            update: asked.update,
            together: asked.together,
        };
        let insert = move |connection: &mut rusqlite::Connection| {
            let transaction = connection.transaction()?;
            let sql = "INSERT INTO jobs (node_id, data) VALUES (?1, '')";
            transaction.execute(sql, [node_id])?;
            job.id = transaction.last_insert_rowid();
            let text = serde_json::to_string(&job)?;
            let sql = "UPDATE jobs SET data = ?1 WHERE id = ?2";
            transaction.execute(sql, params![text, job.id])?;
            transaction.commit()?;
            Ok(job)
        };
        let job = self.db.call(insert).await?;
        lock(&self.jobs).insert(job.id, job.clone());
        self.tell();
        Ok(job)
    }

    fn spawn(&self, state: &AppState, id: i64, request: Option<Request>) {
        let (jobs, state) = (self.clone(), state.clone());
        // The handle is stored before the task can end and take it away.
        let mut tasks = lock(&self.tasks);
        let task = tokio::spawn(async move {
            if let Err(error) = run(&state, id, request).await {
                tracing::error!("job {id}: {error:#}");
                jobs.give_up(id, format!("{error:#}")).await;
            }
            lock(&jobs.tasks).remove(&id);
        });
        tasks.insert(id, task.abort_handle());
    }

    async fn change(&self, id: i64, change: impl FnOnce(&mut Job)) -> Result<()> {
        let change = |job: &mut Job| {
            change(job);
            true
        };
        self.try_change(id, None, change).await.map(|_| ())
    }

    /// `change` answers `false` to leave the job as it is. `output` is saved with the change.
    async fn try_change(
        &self,
        id: i64,
        output: Option<String>,
        change: impl FnOnce(&mut Job) -> bool,
    ) -> Result<bool> {
        let _changing = self.changing.lock().await;
        let mut job = self.get(id)?;
        if !change(&mut job) {
            return Ok(false);
        }
        let text = serde_json::to_string(&job)?;
        self.db
            .call(move |connection| {
                let sql = "UPDATE jobs SET data = ?1, output = coalesce(?3, output) WHERE id = ?2";
                connection.execute(sql, params![text, id, output])?;
                Ok(())
            })
            .await?;
        if let Some(old) = lock(&self.jobs).get_mut(&id) {
            *old = job;
        }
        self.tell();
        Ok(true)
    }

    /// Whether this guest, or one of this node, is being updated.
    pub fn is_updating(&self, node_id: i64, vmid: Option<u32>) -> bool {
        lock(&self.jobs).values().any(|job| {
            job.action == Action::Update
                && job.step != Step::Done
                && job.node_id == node_id
                && vmid.is_none_or(|vmid| job.vmid == vmid)
        })
    }

    /// The update that the agent of this guest has to begin now: its number and its source.
    /// It is saved as given before the agent hears it.
    pub async fn take_update(&self, place: Place) -> Result<Option<(i64, String)>> {
        let waits =
            |job: &&Job| (job.node_id, job.vmid) == place && job.step == Step::WaitingForAgent;
        let found = lock(&self.jobs).values().find(waits).map(|job| job.id);
        let Some(id) = found else { return Ok(None) };
        let now = self.clock.now();
        let mut source = String::new();
        let take = |job: &mut Job| {
            let Some(update) = &mut job.update else {
                return false;
            };
            let asked = update.asked_at.unwrap_or(0);
            if job.step != Step::WaitingForAgent || now - asked > TAKE_LIMIT {
                return false;
            }
            update.given_at = Some(now);
            update.heard_at = Some(now);
            source.clone_from(&update.source);
            job.step = Step::Running;
            true
        };
        let taken = self.try_change(id, None, take).await?;
        Ok(taken.then_some((id, source)))
    }

    /// The agent is working. What is not of its present update is ignored.
    pub async fn set_progress(&self, place: Place, id: i64, output: String) -> Result<()> {
        let now = self.clock.now();
        let hear = |job: &mut Job| {
            let here = (job.node_id, job.vmid) == place && job.step == Step::Running;
            let given = job
                .update
                .as_mut()
                .filter(|update| update.given_at.is_some());
            let Some(update) = given.filter(|_| here) else {
                return false;
            };
            update.heard_at = Some(now);
            update.parts += 1;
            true
        };
        if self.get(id).is_ok() {
            self.try_change(id, Some(output), hear).await?;
        }
        Ok(())
    }

    /// How an update ended. The first word of the agent counts, also after a long silence.
    pub async fn set_result(&self, place: Place, id: i64, result: UpdateResult) -> Result<()> {
        let now = self.clock.now();
        let UpdateResult {
            good,
            reason,
            message,
            kept,
            output,
        } = result;
        let end = |job: &mut Job| {
            let lost = job.outcome == Some(JobOutcome::Unknown)
                && job.reason != Some(Reason::UpdateInterrupted);
            let open = job.step == Step::Running || lost;
            let given = job
                .update
                .as_mut()
                .filter(|update| update.given_at.is_some());
            let Some(update) = given.filter(|_| (job.node_id, job.vmid) == place && open) else {
                return false;
            };
            let (outcome, reason) = match good {
                Some(true) if kept.is_empty() => (JobOutcome::Ok, None),
                Some(true) => (JobOutcome::Warning, Some(Reason::FilesKept)),
                Some(false) => {
                    let reason = match reason.as_str() {
                        "service_missing" => Reason::ServiceMissing,
                        "not_allowed" => Reason::NotAllowed,
                        _ => Reason::NotVerified,
                    };
                    (JobOutcome::Failed, Some(reason))
                }
                None => (JobOutcome::Unknown, Some(Reason::UpdateInterrupted)),
            };
            update.heard_at = Some(now);
            update.kept = kept;
            tracing::info!("guest {}: update ended: {outcome:?}", job.vmid);
            End(outcome, reason, message).write(job, now);
            true
        };
        if self.get(id).is_ok() {
            self.try_change(id, Some(output), end).await?;
        }
        Ok(())
    }

    /// What the agent of a guest wrote until now.
    pub async fn output(&self, id: i64) -> Result<String> {
        self.get(id)?;
        let read = self.db.call(move |connection| {
            let sql = "SELECT output FROM jobs WHERE id = ?1";
            let output = connection.query_row(sql, [id], |row| row.get::<_, Option<String>>(0));
            Ok(output?.unwrap_or_default())
        });
        read.await
    }

    async fn end(&self, id: i64, end: End) -> Result<()> {
        let now = self.clock.now();
        self.change(id, |job| end.write(job, now)).await
    }

    /// Ends a job after an error of Rookery itself, also when the database cannot be written.
    /// Without this the guest would stay busy.
    async fn give_up(&self, id: i64, message: String) {
        let end = End(JobOutcome::Unknown, None, message);
        if self.end(id, end.clone()).await.is_ok() {
            return;
        }
        if let Some(job) = lock(&self.jobs).get_mut(&id) {
            end.write(job, self.clock.now());
        }
        self.tell();
    }

    async fn forget_old(&self) -> Result<()> {
        let limit = self.clock.now() - KEEP;
        let old = |job: &&Job| job.ended.is_some_and(|ended| ended < limit);
        let ids: Vec<_> = lock(&self.jobs)
            .values()
            .filter(old)
            .map(|job| job.id)
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        self.forget(ids).await
    }

    async fn forget(&self, ids: Vec<i64>) -> Result<()> {
        let gone = ids.clone();
        self.db
            .call(move |connection| {
                for id in gone {
                    connection.execute("DELETE FROM jobs WHERE id = ?1", [id])?;
                }
                Ok(())
            })
            .await?;
        lock(&self.jobs).retain(|id, _| !ids.contains(id));
        self.tell();
        Ok(())
    }

    fn tell(&self) {
        self.changes.send_modify(|count| *count += 1);
    }
}

/// What a job sends to Proxmox.
enum Request {
    Power(GuestCommand),
    CreateSnapshot {
        name: String,
        description: String,
        memory: bool,
    },
    RollBack {
        name: String,
        start: bool,
    },
    DeleteSnapshot {
        name: String,
    },
    Create {
        options: Vec<(String, String)>,
        /// Only for what a token cannot do. It is dropped once Proxmox has answered.
        root: Option<PveClient>,
    },
    Clone {
        template: u32,
        options: Vec<(String, String)>,
    },
    Delete {
        purge: bool,
    },
    AddDisk {
        options: Vec<(String, String)>,
        digest: String,
    },
    GrowDisk {
        grow: Grow,
        digest: String,
    },
}

/// The request of a client of the API, as it came.
pub struct ApiRequest {
    pub method: Method,
    pub path: String,
    pub params: Vec<(String, String)>,
}

pub enum SnapshotRequest {
    Create { description: String, memory: bool },
    RollBack,
    Delete,
}

impl Request {
    /// Answers with the task. There is none when Proxmox did it before its answer.
    async fn send(
        &self,
        client: &PveClient,
        node: &str,
        guest: GuestId,
    ) -> Result<Option<String>, PveError> {
        let task = match self {
            Request::Power(command) => client.guest_command(node, guest, *command).await,
            Request::CreateSnapshot {
                name,
                description,
                memory,
            } => {
                client
                    .create_snapshot(node, guest, name, description, *memory)
                    .await
            }
            Request::RollBack { name, start } => client.roll_back(node, guest, name, *start).await,
            Request::DeleteSnapshot { name } => client.delete_snapshot(node, guest, name).await,
            Request::Create { options, root } => {
                let client = root.as_ref().unwrap_or(client);
                client.create_guest(node, guest.kind, options).await
            }
            Request::Clone { template, options } => client.clone_vm(node, *template, options).await,
            Request::Delete { purge } => client.delete_guest(node, guest, *purge).await,
            Request::AddDisk { options, digest } => {
                return client.change_hardware(node, guest, options, digest).await;
            }
            Request::GrowDisk { grow, digest } => {
                let Grow { disk, gib } = grow;
                client.grow_disk(node, guest, disk, *gib, digest).await
            }
        };
        task.map(Some)
    }
}

/// A change to the disks of a guest.
pub enum DiskChange {
    Add(NewDisk),
    Grow(Grow),
}

/// What Proxmox asks for, to keep the RAM of a VM on a storage.
pub const TO_HIBERNATE: &[&str] = &["VM.PowerMgmt", "VM.Config.Disk", "Datastore.AllocateSpace"];

fn is_for_vms(command: GuestCommand) -> bool {
    use GuestCommand::*;
    matches!(command, Reset | Pause | Resume | Hibernate)
}

/// The first of these privileges that the token of the node does not have.
fn lacks(state: &AppState, node_id: i64, needed: &[&str]) -> Option<&'static str> {
    let mut views = state.poller.snapshot().into_iter();
    let view = views.find(|view| view.node.id == node_id)?;
    let mut missing = view.missing_privileges.into_iter();
    let found = missing.find(|missing| needed.contains(&missing.privilege));
    found.map(|missing| missing.privilege)
}

/// Starts or stops a guest. `turn_on_node` is the user's yes to turning on its node too.
pub async fn power(
    state: &AppState,
    node_id: i64,
    vmid: u32,
    command: GuestCommand,
    turn_on_node: bool,
) -> Result<Job> {
    let guest = state.guests.get(node_id, vmid)?;
    let jobs = &state.jobs;
    let may = |running: &Job| command == GuestCommand::Stop && running.gives_way_to_stop();
    if state.poller.online_node(node_id).is_none() {
        if command != GuestCommand::Start {
            return Err(JobError::NodeOff.into());
        }
        return start_with_node(state, node_id, &guest, turn_on_node).await;
    }
    if guest.status.kind != GuestKind::Vm && is_for_vms(command) {
        return Err(JobError::OnlyForVms.into());
    }
    if command == GuestCommand::Hibernate
        && let Some(lacking) = lacks(state, node_id, TO_HIBERNATE)
    {
        return Err(JobError::Lacks(lacking).into());
    }
    // Someone may have changed it a moment ago in Proxmox. If this fails, Proxmox decides.
    let _ = state.poller.read_guests(node_id).await;
    let guest = state.guests.get(node_id, vmid)?;
    match command {
        GuestCommand::Start if guest.status.running => Err(JobError::AlreadyRunning)?,
        GuestCommand::Start => {}
        _ if !guest.status.running => Err(JobError::NotRunning)?,
        GuestCommand::Resume if !guest.status.paused => Err(JobError::NotPaused)?,
        GuestCommand::Pause | GuestCommand::Hibernate if guest.status.paused => {
            Err(JobError::Paused)?
        }
        _ => {}
    }
    let job = jobs.accept(node_id, Asked::new(&guest, command.into()), may);
    let job = job.await?;
    jobs.spawn(state, job.id, Some(Request::Power(command)));
    Ok(job)
}

/// Sends the request of a client of the API and gives back the answer of Proxmox. Its task is
/// followed like the others.
pub async fn pass(
    state: &AppState,
    node_id: i64,
    vmid: u32,
    action: Action,
    detail: &str,
    ApiRequest {
        method,
        path,
        params,
    }: ApiRequest,
) -> Result<Result<Raw, RawError>> {
    let guest = state.guests.get(node_id, vmid)?;
    let client = state.nodes.client(node_id).await?;
    let jobs = &state.jobs;
    let may = |running: &Job| action == Action::Stop && running.gives_way_to_stop();
    let mut asked = Asked::new(&guest, action);
    asked.detail = detail;
    let job = jobs.accept(node_id, asked, may);
    let id = job.await?.id;
    let answer = client.raw(method, &path, &params).await;
    let after = match &answer {
        Ok(raw) if raw.status == 200 => match raw.body["data"].as_str() {
            Some(upid) => {
                let change = jobs.change(id, |job| {
                    job.step = Step::Running;
                    job.upid = Some(upid.to_owned());
                });
                let result = change.await;
                jobs.spawn(state, id, None);
                result
            }
            None => jobs.end(id, End(JobOutcome::Ok, None, String::new())).await,
        },
        // Proxmox may have got it.
        Err(error) if error.status != NOT_CONNECTED => {
            let end = End(
                JobOutcome::Unknown,
                Some(Reason::NoAnswer),
                error.message.clone(),
            );
            jobs.end(id, end).await
        }
        // Nothing happened. The client knows why, and the pages have nothing to follow.
        Ok(_) | Err(_) => jobs.forget(vec![id]).await,
    };
    if let Err(error) = after {
        // The answer is what counts for the client.
        tracing::error!("job {id}: {error:#}");
    }
    Ok(answer)
}

/// Makes, deletes or goes back to a snapshot.
pub async fn snapshot(
    state: &AppState,
    node_id: i64,
    vmid: u32,
    name: String,
    request: SnapshotRequest,
) -> Result<Job> {
    if !is_snapshot_name(&name) {
        return Err(JobError::SnapshotName.into());
    }
    state.guests.get(node_id, vmid)?;
    if state.poller.online_node(node_id).is_none() {
        return Err(JobError::NodeOff.into());
    }
    let _ = state.poller.read_guests(node_id).await;
    let guest = state.guests.get(node_id, vmid)?;
    let detail = name.clone();
    let (action, request) = match request {
        SnapshotRequest::Create {
            description,
            memory,
        } => {
            // Only a running VM has a RAM to keep.
            let memory = memory && guest.status.kind == GuestKind::Vm && guest.status.running;
            let request = Request::CreateSnapshot {
                name,
                description,
                memory,
            };
            (Action::SnapshotCreate, request)
        }
        SnapshotRequest::RollBack => {
            let start = guest.status.running;
            (Action::SnapshotRollback, Request::RollBack { name, start })
        }
        SnapshotRequest::Delete => (Action::SnapshotDelete, Request::DeleteSnapshot { name }),
    };
    let jobs = &state.jobs;
    let mut asked = Asked::new(&guest, action);
    asked.detail = &detail;
    let job = jobs.accept(node_id, asked, |_| false);
    let job = job.await?;
    jobs.spawn(state, job.id, Some(request));
    Ok(job)
}

pub enum New {
    Container(NewContainer),
    Vm(NewVm),
    Clone(NewClone),
}

/// Lets the agent of a guest install the updates of one source, after a snapshot if wanted.
pub async fn install_updates(
    state: &AppState,
    place: Place,
    source: &str,
    snapshot: bool,
) -> Result<Job> {
    let (node_id, vmid) = place;
    state.guests.get(node_id, vmid)?;
    if state.poller.online_node(node_id).is_none() {
        return Err(JobError::NodeOff.into());
    }
    let _ = state.poller.read_guests(node_id).await;
    let guest = state.guests.get(node_id, vmid)?;
    if !guest.status.running {
        return Err(JobError::NotRunning.into());
    }
    let report = state.agents.report(place).map(|(_, report)| report);
    let report = report.filter(|report| report.updates_allowed);
    let sources = report.map(|report| report.sources).unwrap_or_default();
    let found = sources
        .iter()
        .find(|one| one.name == source && one.can_update);
    let found = found.ok_or(JobError::UpdateNotAllowed)?;
    let now = state.clock.now();
    let name = snapshot.then(|| snapshot_name(now));
    let mut asked = Asked::new(&guest, Action::Update);
    asked.detail = &found.title;
    asked.update = Some(Update {
        source: found.name.clone(),
        snapshot: name.clone(),
        asked_at: Some(now),
        given_at: None,
        heard_at: None,
        parts: 0,
        kept: Vec::new(),
    });
    let request = name.map(|name| Request::CreateSnapshot {
        name,
        description: format!("Before the updates of {source}, by Rookery"),
        memory: false,
    });
    if request.is_none() {
        asked.step = Step::WaitingForAgent;
    }
    let job = state.jobs.accept(node_id, asked, |_| false).await?;
    state.jobs.spawn(state, job.id, request);
    Ok(job)
}

/// Like "rookery-20270102-153000", in UTC.
fn snapshot_name(now: i64) -> String {
    let (days, seconds) = (now.div_euclid(86_400), now.rem_euclid(86_400));
    // The years are counted from March, so the day that is not always there is the last.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    let year = year + era * 400 + next;
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    format!("rookery-{year:04}{month:02}{date:02}-{hour:02}{minute:02}{second:02}")
}

/// Makes a guest. What fails before Proxmox gets the request leaves nothing behind. `proof`
/// is only for what a token cannot do.
pub async fn create(state: &AppState, node_id: i64, new: New, proof: Option<Proof>) -> Result<Job> {
    let checked = match &new {
        New::Container(new) => new.check(),
        New::Vm(new) => new.check(),
        New::Clone(new) => new.check(),
    };
    checked.map_err(JobError::Invalid)?;
    let needs_root = matches!(&new, New::Container(new) if new.needs_root());
    let (kind, vmid, name, action, mut request, left) = match new {
        New::Container(new) => {
            let options = new.options();
            let request = Request::Create {
                options,
                root: None,
            };
            let kind = GuestKind::Container;
            (kind, new.vmid, new.name, Action::Create, request, vec![])
        }
        New::Vm(new) => {
            let options = new.options();
            let request = Request::Create {
                options,
                root: None,
            };
            let kind = GuestKind::Vm;
            (kind, new.vmid, new.name, Action::Create, request, vec![])
        }
        New::Clone(new) => {
            let request = Request::Clone {
                template: new.template,
                options: new.clone_options(),
            };
            let mut left = vec![Left::Settings(new.settings())];
            left.extend(new.grow.map(Left::Grow));
            left.extend(new.start.then_some(Left::Start));
            let kind = GuestKind::Vm;
            (kind, new.vmid, new.name, Action::Clone, request, left)
        }
    };
    let client = check_free(state, node_id, vmid).await?;
    // The list can lack guests that the token cannot see. The node knows them all.
    match client.free_id(Some(vmid)).await {
        Err(PveError::Api {
            status: 400,
            message,
        }) => {
            let taken = message.contains("already in use");
            return Err(if taken {
                JobError::IdTaken
            } else {
                JobError::IdRefused(message)
            }
            .into());
        }
        Err(error @ PveError::Api { .. }) => return Err(error.into()),
        _ => {}
    }
    // Last, so nobody types a password for a request that has another mistake.
    if needs_root && let Request::Create { root, .. } = &mut request {
        let proof = proof.ok_or(RootError::PasswordNeeded)?;
        *root = Some(state.roots.enter(state, node_id, proof).await?);
    }
    let asked = Asked {
        guest: GuestId { kind, vmid },
        name: &name,
        action,
        detail: "",
        step: Step::Sending,
        left,
        update: None,
        together: false,
    };
    let job = state.jobs.accept(node_id, asked, |_| false).await?;
    state.jobs.spawn(state, job.id, Some(request));
    Ok(job)
}

async fn check_free(state: &AppState, node_id: i64, vmid: u32) -> Result<PveClient> {
    let client = state.nodes.client(node_id).await?;
    if state.poller.online_node(node_id).is_none() {
        return Err(JobError::NodeOff.into());
    }
    let _ = state.poller.read_guests(node_id).await;
    if state.guests.get(node_id, vmid).is_ok() {
        return Err(JobError::IdTaken.into());
    }
    Ok(client)
}

/// Deletes a guest that is off, if it is still the one that the user saw. `purge` also takes
/// it out of the backup jobs.
pub async fn delete(
    state: &AppState,
    node_id: i64,
    vmid: u32,
    identity: i64,
    name: &str,
    purge: bool,
) -> Result<Job> {
    state.guests.get(node_id, vmid)?;
    let Some(node) = state.poller.online_node(node_id) else {
        return Err(JobError::NodeOff.into());
    };
    // What cannot be checked is not deleted.
    state.poller.read_guests(node_id).await?;
    let guest = state.guests.get(node_id, vmid)?;
    let client = state.nodes.client(node_id).await?;
    let config = client.running_config(&node, guest.status.id()).await?;
    state.guests.confirm(node_id, guest.status.id(), &config);
    if state.guests.identity(node_id, vmid) != Some(identity) {
        return Err(JobError::Replaced.into());
    }
    if guest.status.name != name {
        return Err(JobError::OtherName.into());
    }
    if guest.status.running {
        return Err(JobError::Running.into());
    }
    let asked = Asked::new(&guest, Action::Delete);
    let job = state.jobs.accept(node_id, asked, |_| false).await?;
    let request = Request::Delete { purge };
    state.jobs.spawn(state, job.id, Some(request));
    Ok(job)
}

/// Adds or grows a disk. `digest` is the one of the configuration that the user saw.
pub async fn change_disk(
    state: &AppState,
    node_id: i64,
    vmid: u32,
    change: DiskChange,
    digest: String,
) -> Result<Job> {
    let guest = state.guests.get(node_id, vmid)?;
    let Some(node) = state.poller.online_node(node_id) else {
        return Err(JobError::NodeOff.into());
    };
    let client = state.nodes.client(node_id).await?;
    let id = guest.status.id();
    let config = client.guest_config(&node, id).await?;
    if config.digest != digest {
        return Err(JobError::ConfigChanged.into());
    }
    let known = disks(&config);
    let (action, detail, request) = match change {
        DiskChange::Grow(grow) => {
            let mut known = known.iter();
            if grow.gib == 0 || !known.any(|disk| disk.can_grow && disk.name == grow.disk) {
                return Err(JobError::Invalid(Wrong::Disk).into());
            }
            let name = grow.disk.clone();
            (Action::DiskGrow, name, Request::GrowDisk { grow, digest })
        }
        DiskChange::Add(new) => {
            let mount = new.mount.as_deref();
            let value = new_disk(id.kind, &new.storage, new.gib, mount, new.backup);
            let value = value.map_err(JobError::Invalid)?;
            if mount.is_some() && known.iter().any(|disk| disk.mount.as_deref() == mount) {
                return Err(JobError::Invalid(Wrong::Mount).into());
            }
            let pending = client.pending(&node, id).await?;
            let name = free_name(id.kind, &config, &pending);
            let name = name.ok_or(JobError::Invalid(Wrong::Disk))?;
            let options = vec![(name.clone(), value)];
            (Action::DiskAdd, name, Request::AddDisk { options, digest })
        }
    };
    let mut asked = Asked::new(&guest, action);
    asked.detail = &detail;
    let job = state.jobs.accept(node_id, asked, |_| false).await?;
    state.jobs.spawn(state, job.id, Some(request));
    Ok(job)
}

async fn start_with_node(
    state: &AppState,
    node_id: i64,
    guest: &GuestView,
    turn_on_node: bool,
) -> Result<Job> {
    let allowed = match state.settings.get().await?.node_off {
        NodeOff::Ask => turn_on_node,
        NodeOff::Automatic => true,
        NodeOff::Never => false,
    };
    if !allowed {
        return Err(JobError::NodeOff.into());
    }
    let acting = state.poller.act(node_id).await.ok_or(JobError::NodeOff)?;
    let coming = matches!(acting.view(), View::Starting | View::Rebooting);
    match acting.view() {
        _ if acting.node().mac.is_none() && !coming => Err(PowerError::NoMac)?,
        // It turned on at this very moment, so there is only the guest to start.
        View::Online { .. } | View::Starting | View::Rebooting | View::Off => {}
        View::StoppedByUser => {}
        View::Error(crate::state::ErrorReason::Problem(_)) => Err(JobError::NodeOff)?,
        View::Error(_) => {}
        View::Checking | View::Stopping => Err(JobError::NodeOff)?,
    }
    let online = matches!(acting.view(), View::Online { .. });
    let jobs = &state.jobs;
    let mut asked = Asked::new(guest, Action::Start);
    asked.step = Step::WaitingForNode;
    let job = jobs.accept(node_id, asked, |_| false);
    let job = job.await?;
    if !coming
        && !online
        && let Err(error) = power::start(state, acting).await
    {
        jobs.end(job.id, End::failed(format!("{error:#}"))).await?;
        return Err(error);
    }
    jobs.spawn(state, job.id, None);
    Ok(job)
}

/// Takes a job from its present step to the end.
async fn run(state: &AppState, id: i64, request: Option<Request>) -> Result<()> {
    let jobs = &state.jobs;
    let job = jobs.get(id)?;
    let mut request = request;
    if job.action == Action::Update {
        return follow_update(state, job, request).await;
    }
    if job.step == Step::WaitingForNode {
        match wait_for_node(state, &job).await {
            Wait::Start => {}
            Wait::Running => {
                return finish(state, id, End(JobOutcome::Ok, None, String::new())).await;
            }
            Wait::Failed(reason) => {
                let end = End(JobOutcome::Failed, Some(reason), String::new());
                return finish(state, id, end).await;
            }
        }
        request = Some(Request::Power(GuestCommand::Start));
    }
    if let Some(request) = request
        && let Some(end) = send(state, &job, request).await?
    {
        return finish(state, id, end).await;
    }
    let upid = jobs.get(id)?.upid.unwrap_or_default();
    let mut end = follow(state, job.node_id, &upid).await?;
    // After a restart this can be the task of a step after the clone.
    if let Some(step) = &job.doing {
        end = step.judge(end);
    }
    while end.1.is_none() && matches!(end.0, JobOutcome::Ok | JobOutcome::Warning) {
        let Some(next) = jobs.get(id)?.left.first().cloned() else {
            break;
        };
        let result = do_next(state, &job, &next).await?;
        if result.0 != JobOutcome::Ok {
            end = result;
        }
    }
    finish(state, id, end).await
}

/// Sends a request. Its task is in the job, unless it ended here.
async fn send(state: &AppState, job: &Job, request: Request) -> Result<Option<End>> {
    let jobs = &state.jobs;
    jobs.change(job.id, |job| job.step = Step::Sending).await?;
    let guest = GuestId {
        kind: job.kind,
        vmid: job.vmid,
    };
    let Some(node) = state.poller.online_node(job.node_id) else {
        let end = End(JobOutcome::Failed, Some(Reason::NodeOff), String::new());
        return Ok(Some(end));
    };
    let client = state.nodes.client(job.node_id).await?;
    let upid = match request.send(&client, &node, guest).await {
        Ok(Some(upid)) => upid,
        Ok(None) => return Ok(Some(End(JobOutcome::Ok, None, String::new()))),
        // Proxmox may have got it.
        Err(PveError::Unreachable(message)) => {
            let end = End(JobOutcome::Unknown, Some(Reason::NoAnswer), message);
            return Ok(Some(end));
        }
        Err(error) => return Ok(Some(End::failed(error))),
    };
    let change = jobs.change(job.id, |job| {
        job.step = Step::Running;
        job.upid = Some(upid);
    });
    change.await?;
    Ok(None)
}

/// Makes the snapshot, then waits for the agent. What the agent says changes the job from
/// outside.
async fn follow_update(state: &AppState, job: Job, request: Option<Request>) -> Result<()> {
    let (jobs, id) = (&state.jobs, job.id);
    if job.step != Step::WaitingForAgent && !job.is_given() {
        let end = match request {
            Some(request) => send(state, &job, request).await?,
            None => None,
        };
        let end = match end {
            Some(end) => end,
            None => {
                let upid = jobs.get(id)?.upid.unwrap_or_default();
                follow(state, job.node_id, &upid).await?
            }
        };
        if !matches!(end.0, JobOutcome::Ok | JobOutcome::Warning) {
            let end = End(JobOutcome::Failed, Some(Reason::SnapshotFailed), end.2);
            return jobs.end(id, end).await;
        }
        let now = state.clock.now();
        let change = jobs.change(id, |job| {
            job.step = Step::WaitingForAgent;
            if let Some(update) = &mut job.update {
                update.asked_at = Some(now);
            }
        });
        change.await?;
    }
    loop {
        let now = state.clock.now();
        let stopped = state.poller.online_node(job.node_id).is_some()
            && state
                .guests
                .get(job.node_id, job.vmid)
                .is_ok_and(|guest| !guest.status.running);
        let give_up = |job: &mut Job| {
            let Some(update) = &job.update else {
                return false;
            };
            let end = match (job.step, update.heard_at) {
                (Step::WaitingForAgent, _) if now - update.asked_at.unwrap_or(0) > TAKE_LIMIT => {
                    End(JobOutcome::Failed, Some(Reason::AgentSilent), String::new())
                }
                (Step::Running, Some(_)) if stopped => End(
                    JobOutcome::Unknown,
                    Some(Reason::GuestStopped),
                    String::new(),
                ),
                (Step::Running, Some(heard)) if now - heard > INSTALL_SILENCE => {
                    End(JobOutcome::Unknown, Some(Reason::AgentLost), String::new())
                }
                _ => return false,
            };
            end.write(job, now);
            true
        };
        jobs.try_change(id, None, give_up).await?;
        if jobs.get(id)?.step == Step::Done {
            return Ok(());
        }
        tokio::time::sleep(state.config.timing.follow).await;
    }
}

/// Does one of the steps after a clone. The job says it before it is sent.
async fn do_next(state: &AppState, job: &Job, next: &Left) -> Result<End> {
    let Some(node) = state.poller.online_node(job.node_id) else {
        return Ok(next.judge(End::failed("")));
    };
    let jobs = &state.jobs;
    jobs.change(job.id, |job| {
        job.step = Step::Sending;
        job.doing = Some(job.left.remove(0));
    })
    .await?;
    let client = state.nodes.client(job.node_id).await?;
    let guest = GuestId {
        kind: job.kind,
        vmid: job.vmid,
    };
    let sent = match next {
        Left::Settings(options) => client.change_hardware(&node, guest, options, "").await,
        Left::Grow(Grow { disk, gib }) => {
            let task = client.grow_disk(&node, guest, disk, *gib, "").await;
            task.map(Some)
        }
        Left::Start => {
            let task = client.guest_command(&node, guest, GuestCommand::Start);
            task.await.map(Some)
        }
    };
    let upid = match sent {
        Ok(upid) => upid,
        Err(PveError::Unreachable(message)) => {
            return Ok(End(JobOutcome::Unknown, Some(Reason::NoAnswer), message));
        }
        Err(error) => return Ok(next.judge(End::failed(error))),
    };
    jobs.change(job.id, |job| {
        job.step = Step::Running;
        if let Some(upid) = &upid {
            job.upid = Some(upid.clone());
        }
    })
    .await?;
    let Some(upid) = upid else {
        return Ok(End(JobOutcome::Ok, None, String::new()));
    };
    Ok(next.judge(follow(state, job.node_id, &upid).await?))
}

enum Wait {
    /// The guest is off and its node is on.
    Start,
    /// It started by itself with the node.
    Running,
    Failed(Reason),
}

async fn wait_for_node(state: &AppState, job: &Job) -> Wait {
    loop {
        if state.poller.online_node(job.node_id).is_some()
            && state.poller.read_guests(job.node_id).await.is_ok()
        {
            return match state.guests.get(job.node_id, job.vmid) {
                Ok(guest) if guest.status.running => Wait::Running,
                Ok(_) => Wait::Start,
                Err(_) => Wait::Failed(Reason::GuestGone),
            };
        }
        if state.clock.now() - job.started > NODE_LIMIT {
            return Wait::Failed(Reason::NodeTimeout);
        }
        tokio::time::sleep(state.config.timing.follow).await;
    }
}

async fn follow(state: &AppState, node_id: i64, upid: &str) -> Result<End> {
    let every = state.config.timing.follow;
    let client = state.nodes.client(node_id).await?;
    let (mut looks, mut errors) = (0, 0);
    let mut heard = state.clock.now();
    loop {
        // While the node is off there is nothing to ask. Its tasks are still there afterwards.
        if let Some(node) = state.poller.online_node(node_id) {
            match client.task_state(&node, upid).await {
                Ok(TaskState::Running) => {
                    errors = 0;
                    heard = state.clock.now();
                }
                Ok(TaskState::Ended { outcome, message }) => {
                    let outcome = match outcome {
                        Outcome::Ok => JobOutcome::Ok,
                        Outcome::Warning => JobOutcome::Warning,
                        Outcome::Failed | Outcome::Running => JobOutcome::Failed,
                    };
                    return Ok(End(outcome, None, message));
                }
                Err(PveError::Unreachable(_)) => {}
                Err(error) => {
                    errors += 1;
                    if errors >= MOST_ERRORS {
                        let reason = Some(Reason::TaskForgotten);
                        return Ok(End(JobOutcome::Unknown, reason, error.to_string()));
                    }
                }
            }
        }
        if state.clock.now() - heard > MOST_SILENCE {
            let reason = Some(Reason::NodeLost);
            return Ok(End(JobOutcome::Unknown, reason, String::new()));
        }
        looks += 1;
        let slower = if looks < QUICK_LOOKS { 1 } else { 5 };
        tokio::time::sleep(every * slower).await;
    }
}

/// Reads the guests again before the end, so the pages never show the old state.
async fn finish(state: &AppState, id: i64, mut end: End) -> Result<()> {
    let job = state.jobs.get(id)?;
    let good = matches!(end.0, JobOutcome::Ok | JobOutcome::Warning);
    if good
        && matches!(
            job.action,
            Action::Shutdown | Action::Stop | Action::Hibernate
        )
    {
        state.guests.mark_stopped(job.node_id, job.vmid).await;
    }
    if good && job.action == Action::Delete {
        state.guests.mark_deleted(job.node_id, job.vmid).await;
        state.agents.remove((job.node_id, job.vmid)).await?;
    }
    let _ = tokio::time::timeout(READING_LIMIT, state.poller.read_guests(job.node_id)).await;
    let guest = state.guests.get(job.node_id, job.vmid);
    let running = guest.is_ok_and(|guest| guest.status.running);
    // It started by itself between the check and the request.
    if job.action == Action::Start && job.upid.is_some() && end.0 == JobOutcome::Failed && running {
        end.0 = JobOutcome::Ok;
    }
    let (outcome, action) = (end.0, job.action);
    tracing::info!("guest {}: {action:?} ended: {outcome:?}", job.vmid);
    state.jobs.end(id, end).await
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_have_the_date() {
        for (now, name) in [
            (0, "rookery-19700101-000000"),
            (951_782_399, "rookery-20000228-235959"),
            (951_782_400, "rookery-20000229-000000"),
            (1_798_761_599, "rookery-20261231-235959"),
            (1_800_000_000, "rookery-20270115-080000"),
        ] {
            assert_eq!(snapshot_name(now), name);
            assert!(is_snapshot_name(name));
        }
    }
}
