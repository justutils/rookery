//! VMs and containers.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::guest_store::GuestNotFound;
use crate::guests::{GuestMode, GuestView, Label};

/// Reads the addresses now, so that the page of a guest is never old.
pub async fn get(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
) -> Result<Json<GuestView>, ApiError> {
    let guest = state.guests.get(id, vmid)?;
    state.poller.read_addresses_of(id, &guest.status).await;
    Ok(Json(state.guests.get(id, vmid)?))
}

#[derive(Deserialize)]
pub struct Choices {
    mode: GuestMode,
    labels: Vec<Label>,
}

pub async fn choose(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
    Body(choices): Body<Choices>,
) -> Result<Json<GuestView>, ApiError> {
    let guests = &state.guests;
    let view = guests
        .choose(id, vmid, choices.mode, choices.labels)
        .await?;
    Ok(Json(view))
}

impl From<GuestNotFound> for ApiError {
    fn from(error: GuestNotFound) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "guest_not_found", error.to_string())
    }
}
