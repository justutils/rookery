use axum::Json;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::{OriginalUri, Path, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::auth::same_origin;
use super::console::{not_upgraded, too_many};
use super::reads::{online, refusal};
use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::pve::{Changes, FRAME, HISTORY, Output, PveClient, Transaction, Version};
use crate::root::{Proof, RootError};
use crate::updates::Work;
use crate::upgrade::{self, Outcome, UpgradeError, Way};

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
    let turn = state.checks.enter(id, Work::Check).ok_or_else(busy)?;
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

/// The age of the lists that is still good for an installation, in seconds. After one more
/// day Proxmox refuses them.
const FRESH: i64 = 2 * 24 * 3600;

#[derive(Deserialize)]
pub struct Install {
    proof: Option<Proof>,
    /// Only looks at the last installation, and never starts one.
    #[serde(default)]
    reopen: bool,
}

#[derive(Serialize)]
pub struct Started {
    kept: bool,
}

/// Starts the installation, finds a lost one again, or lets another login see it.
pub async fn upgrade(
    Admin(session): Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Body(Install { proof, reopen }): Body<Install>,
) -> Result<(StatusCode, Json<Started>), ApiError> {
    let (_, node) = online(&state, id).await?;
    let last = state.upgrade_of(id);
    let lost = last
        .as_ref()
        .is_some_and(|last| last.outcome == Some(Outcome::Interrupted));
    let running = last.as_ref().is_some_and(|last| last.outcome.is_none());
    if running || (reopen && !lost) {
        let kept = last.ok_or(&UpgradeError::Gone)?.kept;
        let proof = proof.ok_or(&RootError::PasswordNeeded)?;
        let allowed = tokio::spawn(async move {
            state.roots.enter(&state, id, proof).await?;
            // It can have ended in the meantime. The page then finds how.
            Ok::<_, ApiError>(state.upgrades.allow(id, session.token_hash))
        });
        if !allowed.await.map_err(anyhow::Error::from)?? {
            return Err(ApiError::from(&UpgradeError::Gone));
        }
        return Ok((StatusCode::OK, Json(Started { kept })));
    }
    let way = if lost { Way::Return } else { Way::New };
    if way == Way::New {
        let updates = state.poller.updates_of(id);
        let checked = updates.and_then(|updates| updates.checked_at);
        if checked.is_none_or(|checked| state.clock.now() - checked > FRESH) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "updates_old",
                "The lists of packages are old. Check for updates first",
            ));
        }
    }
    let proof = proof.ok_or(&RootError::PasswordNeeded)?;
    let turn = state.checks.enter(id, Work::Install).ok_or_else(busy)?;
    // An installation that started must be followed, even if nobody waits for this answer.
    let started = tokio::spawn(async move {
        let root = state.roots.enter(&state, id, proof).await?;
        tracing::info!("server {id}: root@pam opens the installation of updates");
        let opened = upgrade::open(&root, &node.pve_node, way, state.config.timing.shell).await;
        drop(root);
        if let Err(error) = &opened
            && let Some(UpgradeError::Gone) = error.downcast_ref()
        {
            state.upgrades.forget(&state, id).await;
        }
        let kept = state
            .upgrades
            .start(&state, id, session.token_hash, opened?, turn)
            .await;
        Ok::<_, ApiError>(Started { kept })
    });
    let started = started.await.map_err(anyhow::Error::from)??;
    Ok((StatusCode::CREATED, Json(started)))
}

/// The terminal of an installation. Without an upgrade it only says whether it can open.
pub async fn terminal(
    Admin(session): Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let asks_upgrade = headers.contains_key(header::UPGRADE);
    if asks_upgrade {
        same_origin(&uri, &headers)?;
    }
    let page = state.upgrades.attach(id, &session.token_hash);
    let page = page.ok_or_else(|| {
        let last = state.upgrade_of(id).and_then(|last| last.outcome);
        let (code, text) = match last {
            Some(Outcome::Interrupted) => (
                "upgrade_lost",
                "The connection to the terminal is lost, and the node goes on",
            ),
            Some(Outcome::Unknown) => (
                "upgrade_unknown",
                "The connection to the terminal is lost, and the installation may have stopped",
            ),
            _ => return ApiError::from(&UpgradeError::Gone),
        };
        ApiError::new(StatusCode::NOT_FOUND, code, text)
    })?;
    let page = page.map_err(|()| {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "upgrade_other_login",
            "This login has not given the password of root@pam",
        )
    })?;
    let place = state.consoles.enter().ok_or_else(too_many)?;
    if !asks_upgrade {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let upgrade = upgrade.map_err(not_upgraded)?;
    let upgrade = upgrade.max_message_size(FRAME).max_frame_size(FRAME);
    Ok(upgrade.on_upgrade(async move |browser| {
        let _place = place;
        upgrade::show(state, session.token_hash, page, browser).await;
    }))
}

impl From<&UpgradeError> for ApiError {
    fn from(error: &UpgradeError) -> ApiError {
        let (status, code) = match error {
            UpgradeError::NotStarted(_) => (StatusCode::BAD_GATEWAY, "upgrade_not_started"),
            UpgradeError::Gone => (StatusCode::NOT_FOUND, "upgrade_gone"),
        };
        ApiError::new(status, code, error.to_string())
    }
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
