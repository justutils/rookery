//! One action on many guests of a node. Proxmox does it with one task, which one reader
//! follows. Each guest has its own job, and its own outcome.

use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use super::{
    Action, Asked, End, Job, JobError, JobOutcome, Jobs, READING_LIMIT, Reason, Step, TO_HIBERNATE,
    follow, lacks, lock,
};
use crate::AppState;
use crate::guests::GuestView;
use crate::pve::{BULK_ACTIONS, GuestId, GuestKind, GuestStatus, How, Many, PveError, Version};

/// A guest of the request. Without an identity it is whoever has the ID now.
pub struct Wanted {
    pub vmid: u32,
    pub identity: Option<String>,
}

/// Who does not take part, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOut {
    Busy,
    NotFound,
    AlreadySo,
    Template,
    NotAVm,
    Paused,
}

#[derive(Debug, Serialize)]
pub struct Skipped {
    pub vmid: u32,
    pub why: LeftOut,
}

#[derive(Debug, Serialize)]
pub struct Accepted {
    pub jobs: Vec<Job>,
    pub left_out: Vec<Skipped>,
    /// There is none when nothing was sent, or when the answer was lost.
    #[serde(skip)]
    pub upid: Option<String>,
}

/// Who asks decides what happens to those who cannot take part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Others {
    /// They are left out.
    Skip,
    /// Proxmox hears of them too and says what it thinks. A busy one refuses it all.
    Send,
}

/// Another action holds this guest.
#[derive(Debug, thiserror::Error)]
#[error("Another action is running on guest {}", guest.vmid)]
pub struct Held {
    pub guest: GuestId,
    pub running: Action,
}

impl From<Many> for Action {
    fn from(what: Many) -> Action {
        match what {
            Many::Start => Action::Start,
            Many::Shutdown => Action::Shutdown,
            Many::Hibernate => Action::Hibernate,
        }
    }
}

fn is_so(action: Action, guest: &GuestStatus) -> bool {
    match action {
        Action::Start => guest.running && !guest.paused,
        Action::Hibernate => guest.is_hibernated(),
        _ => !guest.running,
    }
}

/// Why this one has no part in it.
fn why_not(what: Many, how: How, guest: &GuestStatus) -> Option<LeftOut> {
    if guest.template {
        return Some(LeftOut::Template);
    }
    if what == Many::Hibernate && guest.kind != GuestKind::Vm {
        return Some(LeftOut::NotAVm);
    }
    match what {
        Many::Start if guest.running && !guest.paused => Some(LeftOut::AlreadySo),
        Many::Shutdown | Many::Hibernate if !guest.running => Some(LeftOut::AlreadySo),
        // Nobody inside hears the request. Proxmox goes on only by force.
        Many::Shutdown if guest.paused && how.force_stop == Some(false) => Some(LeftOut::Paused),
        Many::Hibernate if guest.paused => Some(LeftOut::Paused),
        _ => None,
    }
}

/// Starts or stops many guests with one request.
pub async fn many(
    state: &AppState,
    node_id: i64,
    what: Many,
    wanted: Vec<Wanted>,
    how: How,
    others: Others,
) -> Result<Accepted> {
    let node = state.poller.online_node(node_id);
    let node = node.ok_or(JobError::NodeOff)?;
    let mut views = state.poller.snapshot().into_iter();
    let version = views.find(|view| view.node.id == node_id);
    let version = version.and_then(|view| view.pve_version);
    if version.is_some_and(|version| !Version { version }.is_at_least(BULK_ACTIONS)) {
        return Err(JobError::NoBulkActions.into());
    }
    if what == Many::Hibernate
        && let Some(lacking) = lacks(state, node_id, TO_HIBERNATE)
    {
        return Err(JobError::Lacks(lacking).into());
    }
    // As for one guest: if this fails, Proxmox decides.
    let _ = state.poller.read_guests(node_id).await;

    let mut left_out = Vec::new();
    let mut able: Vec<GuestView> = Vec::new();
    let mut everybody = Vec::new();
    let mut seen = HashSet::new();
    for Wanted { vmid, identity } in wanted {
        if !seen.insert(vmid) {
            continue;
        }
        let guest = state.guests.get(node_id, vmid).ok();
        let same = |guest: &GuestView| {
            let known = identity.as_ref();
            known.is_none_or(|known| !known.is_empty() && *known == guest.identity)
        };
        let Some(guest) = guest.filter(same) else {
            left_out.push(Skipped {
                vmid,
                why: LeftOut::NotFound,
            });
            continue;
        };
        everybody.push(vmid);
        match why_not(what, how, &guest.status) {
            Some(why) => left_out.push(Skipped { vmid, why }),
            None => able.push(guest),
        }
    }
    let jobs = &state.jobs;
    let (accepted, busy) = jobs.accept_all(node_id, &able, what.into(), others).await?;
    left_out.extend(busy.into_iter().map(|vmid| Skipped {
        vmid,
        why: LeftOut::Busy,
    }));
    left_out.sort_by_key(|skipped| skipped.vmid);

    let ids: Vec<_> = accepted.iter().map(|job| job.id).collect();
    let vmids = match others {
        Others::Skip => accepted.iter().map(|job| job.vmid).collect(),
        Others::Send => everybody,
    };
    let mut done = Accepted {
        jobs: accepted,
        left_out,
        upid: None,
    };
    // For Proxmox, nobody in the list is everybody.
    if vmids.is_empty() {
        return Ok(done);
    }
    let sent = match state.nodes.client(node_id).await {
        Ok(client) => client.many(what, &vmids, how).await,
        Err(error) => {
            jobs.forget(ids).await?;
            return Err(error);
        }
    };
    match sent {
        Ok(upid) => {
            for id in &ids {
                let change = jobs.change(*id, |job| {
                    job.step = Step::Running;
                    job.upid = Some(upid.clone());
                });
                change.await?;
            }
            jobs.spawn_many(state, node_id, ids.clone(), upid.clone());
            done.upid = Some(upid);
        }
        // Proxmox may have got it.
        Err(PveError::Unreachable(message)) => {
            let end = End(JobOutcome::Unknown, Some(Reason::NoAnswer), message);
            for id in &ids {
                jobs.end(*id, end.clone()).await?;
            }
        }
        Err(error) => {
            jobs.forget(ids).await?;
            return Err(error.into());
        }
    }
    done.jobs = ids.iter().filter_map(|id| jobs.get(*id).ok()).collect();
    tracing::info!("server {node_id}, {node}: {what:?} of {} guests", ids.len());
    Ok(done)
}

impl Jobs {
    /// A job for each free guest, and the IDs of the busy ones.
    async fn accept_all(
        &self,
        node_id: i64,
        guests: &[GuestView],
        action: Action,
        others: Others,
    ) -> Result<(Vec<Job>, Vec<u32>)> {
        let _accepting = self.accepting.lock().await;
        self.forget_old().await?;
        let (mut free, mut busy) = (Vec::new(), Vec::new());
        for guest in guests {
            let id = guest.status.id();
            match self.running_on(node_id, id.vmid, |_| false) {
                Some(running) if others == Others::Send => {
                    return Err(Held { guest: id, running }.into());
                }
                Some(_) => busy.push(id.vmid),
                None => free.push(guest),
            }
        }
        let mut jobs = Vec::new();
        for guest in free {
            let mut asked = Asked::new(guest, action);
            asked.together = true;
            jobs.push(self.insert(node_id, asked).await?);
        }
        Ok((jobs, busy))
    }

    /// Follows the one task of these jobs.
    pub(super) fn spawn_many(&self, state: &AppState, node_id: i64, ids: Vec<i64>, upid: String) {
        if ids.is_empty() {
            return;
        }
        let (jobs, state) = (self.clone(), state.clone());
        // The handles are stored before the task can end and take them away.
        let mut tasks = lock(&self.tasks);
        let all = ids.clone();
        let task = tokio::spawn(async move {
            if let Err(error) = run(&state, node_id, &ids, &upid).await {
                tracing::error!("jobs {ids:?}: {error:#}");
                for id in &ids {
                    let job = jobs.get(*id);
                    if job.is_ok_and(|job| job.step != Step::Done) {
                        jobs.give_up(*id, format!("{error:#}")).await;
                    }
                }
            }
            lock(&jobs.tasks).retain(|id, _| !ids.contains(id));
        });
        for id in all {
            tasks.insert(id, task.abort_handle());
        }
    }

    /// Goes on with the tasks of many guests after a restart.
    pub(super) fn resume_many(&self, state: &AppState, saved: &[Job]) {
        let mine = |job: &&Job| job.together && job.step == Step::Running;
        let key = |job: &Job| (job.node_id, job.upid.clone().unwrap_or_default());
        let tasks: BTreeSet<_> = saved.iter().filter(mine).map(key).collect();
        for task in tasks {
            let own = saved.iter().filter(mine).filter(|job| key(job) == task);
            let ids = own.map(|job| job.id).collect();
            self.spawn_many(state, task.0, ids, task.1);
        }
    }
}

async fn run(state: &AppState, node_id: i64, ids: &[i64], upid: &str) -> Result<()> {
    let mut stopped = HashSet::new();
    let end = tokio::select! {
        end = follow(state, node_id, upid) => end?,
        never = mark_those_that_stop(state, ids, &mut stopped) => match never {},
    };
    // The same for all of them: what they are now, after the task.
    let is_fresh = read_after(state, node_id).await;
    let all_good = end.0 == JobOutcome::Ok;
    mark_stopped(state, ids, &mut stopped, all_good).await;
    for id in ids {
        let job = state.jobs.get(*id)?;
        let end = judge(state, &job, end.clone(), is_fresh);
        let (vmid, action, outcome) = (job.vmid, job.action, end.0);
        tracing::info!("guest {vmid}: {action:?} ended: {outcome:?}");
        state.jobs.end(*id, end).await?;
    }
    Ok(())
}

/// Reads the guests, and tries again if it fails: the outcome of each one depends on it.
async fn read_after(state: &AppState, node_id: i64) -> bool {
    for wait in [0, 1, 2] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        let reading = state.poller.read_guests(node_id);
        let reading = tokio::time::timeout(READING_LIMIT, reading).await;
        if reading.is_ok_and(|result| result.is_ok()) {
            return true;
        }
    }
    false
}

/// The task fails as a whole if one guest does, and its names are only in its text. So each
/// guest is judged by what it is now.
fn judge(state: &AppState, job: &Job, end: End, is_fresh: bool) -> End {
    let End(outcome, _, message) = &end;
    if matches!(outcome, JobOutcome::Ok | JobOutcome::Unknown) {
        return end;
    }
    if !is_fresh {
        return End(JobOutcome::Unknown, None, message.clone());
    }
    match state.guests.get(job.node_id, job.vmid) {
        Ok(guest) if is_so(job.action, &guest.status) => End(JobOutcome::Ok, None, String::new()),
        Ok(_) => End(JobOutcome::Failed, None, message.clone()),
        Err(_) => End(JobOutcome::Failed, Some(Reason::GuestGone), message.clone()),
    }
}

/// The task can wait for minutes for one guest. Meanwhile those that are already off must not
/// look as if they went off by themselves.
async fn mark_those_that_stop(
    state: &AppState,
    ids: &[i64],
    stopped: &mut HashSet<u32>,
) -> std::convert::Infallible {
    let mut changes = state.guests.subscribe();
    loop {
        mark_stopped(state, ids, stopped, false).await;
        if changes.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// With `all` also those that were still on at the last reading.
async fn mark_stopped(state: &AppState, ids: &[i64], stopped: &mut HashSet<u32>, all: bool) {
    for job in ids.iter().filter_map(|id| state.jobs.get(*id).ok()) {
        if job.action == Action::Start || stopped.contains(&job.vmid) {
            continue;
        }
        let guest = state.guests.get(job.node_id, job.vmid);
        if guest.is_ok_and(|guest| all || !guest.status.running) {
            state.guests.mark_stopped(job.node_id, job.vmid).await;
            stopped.insert(job.vmid);
        }
    }
}
