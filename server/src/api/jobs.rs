//! Actions on guests, and the setting that decides about their node.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::create::Wrong;
use crate::jobs::{self, Job, JobError, Others, Wanted};
use crate::pve::{GuestCommand, How, Many};
use crate::settings::Settings;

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

pub async fn reset(_: Admin, State(state): State<AppState>, guest: Guest) -> Accepted {
    power(state, guest, GuestCommand::Reset, false).await
}

pub async fn pause(_: Admin, State(state): State<AppState>, guest: Guest) -> Accepted {
    power(state, guest, GuestCommand::Pause, false).await
}

pub async fn resume(_: Admin, State(state): State<AppState>, guest: Guest) -> Accepted {
    power(state, guest, GuestCommand::Resume, false).await
}

pub async fn hibernate(_: Admin, State(state): State<AppState>, guest: Guest) -> Accepted {
    power(state, guest, GuestCommand::Hibernate, false).await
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

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Start,
    Shutdown,
    Hibernate,
}

#[derive(Deserialize)]
struct Chosen {
    vmid: u32,
    identity: String,
}

#[derive(Deserialize)]
pub struct Together {
    action: What,
    guests: Vec<Chosen>,
}

/// One action on many guests of a node. The answer says who does not take part.
pub async fn many(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Body(Together { action, guests }): Body<Together>,
) -> Result<(StatusCode, Json<jobs::Accepted>), ApiError> {
    let what = match action {
        What::Start => Many::Start,
        What::Shutdown => Many::Shutdown,
        What::Hibernate => Many::Hibernate,
    };
    let guests = guests.into_iter().map(|Chosen { vmid, identity }| Wanted {
        vmid,
        identity: Some(identity),
    });
    let guests = guests.collect();
    let how = How {
        // Only a button that says so stops by force.
        force_stop: (action == What::Shutdown).then_some(false),
        ..How::default()
    };
    // It goes on when the page closes, like the action on one guest.
    let action = async move { jobs::many(&state, id, what, guests, how, Others::Skip).await };
    let result = tokio::spawn(action).await;
    let accepted = result.map_err(anyhow::Error::from)??;
    Ok((StatusCode::ACCEPTED, Json(accepted)))
}

pub(super) fn accepted(result: Result<anyhow::Result<Job>, tokio::task::JoinError>) -> Accepted {
    let job = result.map_err(anyhow::Error::from)??;
    tracing::info!("guest {}: {:?} requested", job.vmid, job.action);
    Ok((StatusCode::ACCEPTED, Json(job)))
}

pub async fn dismiss(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.jobs.dismiss(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Output {
    text: String,
}

/// What an agent wrote while it installed.
pub async fn output(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Output>, ApiError> {
    let text = state.jobs.output(id).await?;
    Ok(Json(Output { text }))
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

fn wrong_field(wrong: Wrong) -> &'static str {
    match wrong {
        Wrong::Id => "create_id",
        Wrong::Name => "create_name",
        Wrong::Template => "create_template",
        Wrong::Password => "create_password",
        Wrong::Keys => "create_keys",
        Wrong::NoWayIn => "create_no_way_in",
        Wrong::Storage => "create_storage",
        Wrong::Disk => "create_disk",
        Wrong::Cores => "create_cores",
        Wrong::Memory => "create_memory",
        Wrong::Bridge => "create_bridge",
        Wrong::Vlan => "create_vlan",
        Wrong::Address => "create_address",
        Wrong::Gateway => "create_gateway",
        Wrong::Address6 => "create_address6",
        Wrong::Gateway6 => "create_gateway6",
        Wrong::Mount => "create_mount",
        Wrong::Device => "create_device",
        Wrong::Features => "create_features",
        Wrong::User => "create_user",
    }
}

impl From<&JobError> for ApiError {
    fn from(error: &JobError) -> ApiError {
        let (status, code) = match error {
            JobError::Busy(_) => (StatusCode::CONFLICT, "guest_busy"),
            JobError::AlreadyRunning => (StatusCode::CONFLICT, "already_running"),
            JobError::NotRunning => (StatusCode::CONFLICT, "not_running"),
            JobError::Paused => (StatusCode::CONFLICT, "guest_paused"),
            JobError::NotPaused => (StatusCode::CONFLICT, "guest_not_paused"),
            JobError::OnlyForVms => (StatusCode::UNPROCESSABLE_ENTITY, "only_for_vms"),
            JobError::NoBulkActions => (StatusCode::CONFLICT, "bulk_needs_9_0_13"),
            JobError::Lacks(_) => (StatusCode::FORBIDDEN, "missing_privilege"),
            JobError::UpdateNotAllowed => (StatusCode::CONFLICT, "update_not_allowed"),
            JobError::NodeOff => (StatusCode::CONFLICT, "node_off"),
            JobError::SnapshotName => (StatusCode::UNPROCESSABLE_ENTITY, "snapshot_name"),
            JobError::NotFound => (StatusCode::NOT_FOUND, "job_not_found"),
            JobError::IdRefused(_) => (StatusCode::CONFLICT, "id_refused"),
            JobError::IdTaken => (StatusCode::CONFLICT, "id_taken"),
            JobError::Running => (StatusCode::CONFLICT, "guest_running"),
            JobError::OtherName => (StatusCode::UNPROCESSABLE_ENTITY, "other_name"),
            JobError::Replaced => (StatusCode::CONFLICT, "guest_replaced"),
            JobError::ConfigChanged => (StatusCode::CONFLICT, "config_changed"),
            JobError::Invalid(wrong) => (StatusCode::UNPROCESSABLE_ENTITY, wrong_field(*wrong)),
        };
        ApiError::new(status, code, error.to_string())
    }
}

impl From<JobError> for ApiError {
    fn from(error: JobError) -> ApiError {
        (&error).into()
    }
}
