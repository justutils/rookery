//! Actions on guests, and the setting that decides about their node.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::jobs::{self, Job, JobError};
use crate::pve::GuestCommand;
use crate::settings::Settings;

/// The lines of a task that the page of a job shows.
const LINES: u32 = 2000;

type Guest = Path<(i64, u32)>;
pub(super) type Accepted = Result<(StatusCode, Json<Job>), ApiError>;

#[derive(Deserialize)]
pub struct Start {
    #[serde(default)]
    turn_on_node: bool,
}

pub async fn start(
    _: Admin,
    State(state): State<AppState>,
    guest: Guest,
    Body(Start { turn_on_node }): Body<Start>,
) -> Accepted {
    power(state, guest, GuestCommand::Start, turn_on_node).await
}

pub async fn shutdown(_: Admin, State(state): State<AppState>, guest: Guest) -> Accepted {
    power(state, guest, GuestCommand::Shutdown, false).await
}

pub async fn stop(_: Admin, State(state): State<AppState>, guest: Guest) -> Accepted {
    power(state, guest, GuestCommand::Stop, false).await
}

pub async fn reboot(_: Admin, State(state): State<AppState>, guest: Guest) -> Accepted {
    power(state, guest, GuestCommand::Reboot, false).await
}

async fn power(
    state: AppState,
    Path((id, vmid)): Guest,
    command: GuestCommand,
    turn_on_node: bool,
) -> Accepted {
    // It goes on when the page closes, so an accepted job is never left without its task.
    let action = async move { jobs::power(&state, id, vmid, command, turn_on_node).await };
    accepted(tokio::spawn(action).await)
}

pub(super) fn accepted(result: Result<anyhow::Result<Job>, tokio::task::JoinError>) -> Accepted {
    let job = result.map_err(anyhow::Error::from)??;
    tracing::info!("guest {}: {:?} requested", job.vmid, job.action);
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// What the Proxmox task of a job wrote.
pub async fn log(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<String>>, ApiError> {
    let job = state.jobs.get(id)?;
    let Some(upid) = job.upid else {
        return Ok(Json(Vec::new()));
    };
    let node = state.poller.online_node(job.node_id);
    let node = node.ok_or(JobError::NodeOff)?;
    let client = state.nodes.client(job.node_id).await?;
    Ok(Json(client.task_log(&node, &upid, 0, LINES).await?))
}

pub async fn dismiss(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.jobs.dismiss(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn settings(_: Admin, State(state): State<AppState>) -> Result<Json<Settings>, ApiError> {
    Ok(Json(state.settings.get().await?))
}

pub async fn save_settings(
    _: Admin,
    State(state): State<AppState>,
    Body(settings): Body<Settings>,
) -> Result<Json<Settings>, ApiError> {
    state.settings.save(settings).await?;
    Ok(Json(settings))
}

impl From<&JobError> for ApiError {
    fn from(error: &JobError) -> ApiError {
        let (status, code) = match error {
            JobError::Busy => (StatusCode::CONFLICT, "guest_busy"),
            JobError::AlreadyRunning => (StatusCode::CONFLICT, "already_running"),
            JobError::NotRunning => (StatusCode::CONFLICT, "not_running"),
            JobError::NodeOff => (StatusCode::CONFLICT, "node_off"),
            JobError::SnapshotName => (StatusCode::UNPROCESSABLE_ENTITY, "snapshot_name"),
            JobError::NotFound => (StatusCode::NOT_FOUND, "job_not_found"),
        };
        ApiError::new(status, code, error.to_string())
    }
}

impl From<JobError> for ApiError {
    fn from(error: JobError) -> ApiError {
        (&error).into()
    }
}
