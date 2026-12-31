use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use super::reads::{online, refusal};
use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::pve::{Changes, HISTORY, Output, PveClient, Transaction, Version};
use crate::root::{Proof, RootError};

const TRANSACTIONS: u32 = 50;

/// Every pending package. Pages that only count them use the events.
pub async fn list(_: Admin, State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let updates = state.poller.updates();
    let list: Vec<_> = updates.iter().map(|updates| &**updates).collect();
    Ok(Json(
        serde_json::to_value(list).map_err(anyhow::Error::from)?,
    ))
}

#[derive(Deserialize)]
pub struct WithProof {
    proof: Option<Proof>,
}

/// Answers once Proxmox has accepted the password. The rest goes on by itself.
pub async fn check(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Body(WithProof { proof }): Body<WithProof>,
) -> Result<StatusCode, ApiError> {
    let (_, node) = online(&state, id).await?;
    let proof = proof.ok_or(&RootError::PasswordNeeded)?;
    let turn = state.checks.enter(id).ok_or_else(busy)?;
    // A login that nobody waits for would leave its attempt counted as failed.
    let started = tokio::spawn(async move {
        let root = state.roots.enter(&state, id, proof).await?;
        tracing::info!("server {id}: root@pam checks for updates");
        state.checks.start(&state, turn, node.pve_node, root);
        Ok::<_, ApiError>(())
    });
    started.await.map_err(anyhow::Error::from)??;
    Ok(StatusCode::ACCEPTED)
}

/// What the pending packages change, from the last check.
pub async fn changes(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let updates = state.poller.updates_of(id);
    let found = updates.and_then(|updates| state.checks.changes(&updates));
    let found = found.ok_or_else(|| {
        let text = "The changes are read by a check with the password of root@pam";
        ApiError::new(StatusCode::NOT_FOUND, "not_checked", text)
    })?;
    Ok(Json(
        json!({ "packages_of": found.at, "list": *found.list }),
    ))
}

fn busy() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "updates_busy",
        "This server is already checking or installing updates",
    )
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
