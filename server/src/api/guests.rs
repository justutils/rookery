//! VMs and containers.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::guest_store::GuestNotFound;
use crate::guests::{GuestMode, GuestView, Label, Link};
use crate::links::{check_links, first_address, suggest};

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

pub async fn set_links(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
    Body(links): Body<Vec<Link>>,
) -> Result<Json<GuestView>, ApiError> {
    check_links(&links)
        .map_err(|text| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_link", text))?;
    Ok(Json(state.guests.set_links(id, vmid, links).await?))
}

/// Looks for web pages on the guest, because the user asked.
pub async fn suggest_links(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
) -> Result<Json<Vec<Link>>, ApiError> {
    let guest = state.guests.get(id, vmid)?;
    let address = first_address(&guest.networks).ok_or_else(|| {
        let text = "The address of this guest is not known";
        ApiError::new(StatusCode::CONFLICT, "no_address", text)
    })?;
    Ok(Json(suggest(address).await))
}

impl From<GuestNotFound> for ApiError {
    fn from(error: GuestNotFound) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "guest_not_found", error.to_string())
    }
}
