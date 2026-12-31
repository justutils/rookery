use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde_json::Value;

use super::reads::{online, refusal};
use super::{Admin, ApiError};
use crate::AppState;
use crate::pve::{Changes, HISTORY, Output, PveClient, Transaction, Version};

const TRANSACTIONS: u32 = 50;

/// Every pending package. Pages that only count them use the events.
pub async fn list(_: Admin, State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let updates = state.poller.updates();
    let list: Vec<_> = updates.iter().map(|updates| &**updates).collect();
    Ok(Json(
        serde_json::to_value(list).map_err(anyhow::Error::from)?,
    ))
}

/// What the node installed, the newest first.
pub async fn history(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Transaction>>, ApiError> {
    let (client, node) = recent(&state, id).await?;
    let list = client.apt_history(&node, TRANSACTIONS).await;
    Ok(Json(list.map_err(refusal)?))
}

pub async fn transaction_changes(
    _: Admin,
    State(state): State<AppState>,
    Path((id, start, index)): Path<(i64, i64, u32)>,
) -> Result<Json<Vec<Changes>>, ApiError> {
    let (client, node) = recent(&state, id).await?;
    let list = client.transaction_changes(&node, start, index).await;
    Ok(Json(list.map_err(refusal)?))
}

pub async fn transaction_log(
    _: Admin,
    State(state): State<AppState>,
    Path((id, start, index)): Path<(i64, i64, u32)>,
) -> Result<Json<Output>, ApiError> {
    let (client, node) = recent(&state, id).await?;
    let log = client.transaction_log(&node, start, index).await;
    Ok(Json(log.map_err(refusal)?))
}

/// A node that is on and has the history.
async fn recent(state: &AppState, id: i64) -> Result<(PveClient, String), ApiError> {
    let (client, node) = online(state, id).await?;
    let version = Version {
        version: node.version.unwrap_or_default(),
    };
    if !version.is_at_least(HISTORY) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "updates_too_old",
            "The history of updates needs Proxmox VE 9.2.31",
        ));
    }
    Ok((client, node.pve_node))
}
