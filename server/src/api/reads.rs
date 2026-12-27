//! What a widget reads from a node while someone looks at it.

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Admin, ApiError};
use crate::AppState;
use crate::cache::What;
use crate::nodes::SaveError;
use crate::pve::{LOG_LEVELS, Level, PveClient, PveError, Range, Sample, Version};
use crate::state::View;

const TASKS: u32 = 50;
const MESSAGES: u32 = 100;
const MESSAGE_LENGTH: usize = 2000;

#[derive(Deserialize)]
pub struct HistoryQuery {
    range: Range,
}

#[derive(Deserialize)]
pub struct LogQuery {
    level: Level,
}

pub async fn history(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let range = query.map_err(invalid)?.range;
    let (client, node) = online(&state, id).await?;
    let read = async {
        let rows = client.history(&node.pve_node, range).await;
        json_bytes(&thin(&rows.map_err(refusal)?, slot(range)))
    };
    let keep = Duration::from_secs(30);
    let bytes = state.cache.get((id, What::History(range)), keep, read);
    Ok(json_response(bytes.await?))
}

pub async fn tasks(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let (client, node) = online(&state, id).await?;
    let read = async {
        let mut tasks = client.tasks(&node.pve_node, TASKS).await.map_err(refusal)?;
        tasks.sort_by_key(|task| std::cmp::Reverse(task.started));
        json_bytes(&tasks)
    };
    let bytes = state
        .cache
        .get((id, What::Tasks), Duration::from_secs(10), read);
    Ok(json_response(bytes.await?))
}

pub async fn log(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    query: Result<Query<LogQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let level = query.map_err(invalid)?.level;
    let (client, node) = online(&state, id).await?;
    let version = Version {
        version: node.version.unwrap_or_default(),
    };
    let level = version.is_at_least(LOG_LEVELS).then_some(level);
    let read = async {
        let entries = client.journal(&node.pve_node, level, MESSAGES).await;
        let mut entries = entries.map_err(refusal)?;
        entries.reverse();
        for entry in &mut entries {
            shorten(&mut entry.message);
        }
        json_bytes(&json!({ "levels": level.is_some(), "entries": entries }))
    };
    let bytes = state
        .cache
        .get((id, What::Log(level)), Duration::from_secs(10), read);
    Ok(json_response(bytes.await?))
}

pub(super) struct Online {
    pub pve_node: String,
    pub version: Option<String>,
    /// The token cannot open the consoles of all the guests.
    pub lacks_console: bool,
}

/// A node that is off is not contacted: the page would only wait.
pub(super) async fn online(state: &AppState, id: i64) -> Result<(PveClient, Online), ApiError> {
    let views = state.poller.snapshot();
    let view = views.into_iter().find(|view| view.node.id == id);
    let view = view.ok_or_else(|| anyhow::Error::from(SaveError::NotFound))?;
    if !matches!(view.view, View::Online { .. }) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "node_off",
            "The server is not on",
        ));
    }
    let node = Online {
        pve_node: view.node.pve_node,
        version: view.pve_version,
        lacks_console: view
            .missing_privileges
            .iter()
            .any(|missing| missing.privilege == "VM.Console"),
    };
    Ok((state.nodes.client(id).await?, node))
}

pub(super) fn refusal(error: PveError) -> ApiError {
    match error {
        PveError::Forbidden(message) => {
            ApiError::new(StatusCode::FORBIDDEN, "missing_privilege", message)
        }
        error => error.into(),
    }
}

pub(super) fn invalid(_: QueryRejection) -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        "The request is not valid",
    )
}

fn json_bytes(data: &impl Serialize) -> Result<Bytes, ApiError> {
    let text = serde_json::to_vec(data).map_err(anyhow::Error::from)?;
    Ok(text.into())
}

fn json_response(bytes: Bytes) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], bytes).into_response()
}

pub(super) fn shorten(message: &mut String) {
    if let Some((end, _)) = message.char_indices().nth(MESSAGE_LENGTH) {
        message.truncate(end);
        message.push('…');
    }
}

/// The length of a slot. It gives about 240 rows, or one for each row that Proxmox has.
fn slot(range: Range) -> i64 {
    const HOUR: i64 = 3600;
    match range {
        Range::Hour => 60,
        Range::Day => HOUR / 10,
        Range::Week => HOUR / 10 * 7,
        Range::Month => 3 * HOUR,
        Range::Year => 48 * HOUR,
    }
}

/// Averages the rows in slots of time. The slots start at the same moments for every node, so
/// the page can add them up. A slot without values stays empty.
fn thin(rows: &[Sample], slot: i64) -> Vec<Sample> {
    rows.chunk_by(|a, b| a.time / slot == b.time / slot)
        .map(|rows| {
            let average = |pick: fn(&Sample) -> Option<f64>| {
                let values: Vec<_> = rows.iter().filter_map(pick).collect();
                (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
            };
            Sample {
                time: rows[0].time / slot * slot,
                cpu: average(|row| row.cpu),
                cores: average(|row| row.cores),
                memory_used: average(|row| row.memory_used),
                memory_total: average(|row| row.memory_total),
                net_in: average(|row| row.net_in),
                net_out: average(|row| row.net_out),
            }
        })
        .collect()
}
