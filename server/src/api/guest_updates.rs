//! The updates of VMs and containers, for the pages.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::jobs::{Accepted, accepted};
use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::agents::Summary;
use crate::agents::protocol::Report;
use crate::jobs::{self, JobError};

pub async fn list(_: Admin, State(state): State<AppState>) -> Json<Vec<Summary>> {
    Json(state.agents.summaries(state.clock.now()))
}

#[derive(Serialize)]
pub struct Found {
    checked_at: i64,
    #[serde(flatten)]
    report: Report,
}

/// Every package. Pages that only count them use the events.
pub async fn get(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
) -> Result<Json<Found>, ApiError> {
    state.guests.get(id, vmid)?;
    let (checked_at, report) = state.agents.report((id, vmid)).ok_or_else(no_agent)?;
    Ok(Json(Found { checked_at, report }))
}

fn no_agent() -> ApiError {
    let text = "The agent of this guest has not reported yet";
    ApiError::new(StatusCode::NOT_FOUND, "no_agent", text)
}

/// The agent hears it within a minute.
pub async fn check(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
) -> Result<StatusCode, ApiError> {
    let guest = state.guests.get(id, vmid)?;
    state.poller.online_node(id).ok_or(JobError::NodeOff)?;
    if !guest.status.running {
        return Err((&JobError::NotRunning).into());
    }
    if !state.agents.ask_check((id, vmid), state.clock.now()) {
        return Err(no_agent());
    }
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
pub struct Install {
    source: String,
    snapshot: bool,
}

pub async fn install(
    _: Admin,
    State(state): State<AppState>,
    Path(place): Path<(i64, u32)>,
    Body(Install { source, snapshot }): Body<Install>,
) -> Accepted {
    // It goes on when the page closes.
    let action = async move { jobs::install_updates(&state, place, &source, snapshot).await };
    accepted(tokio::spawn(action).await)
}
