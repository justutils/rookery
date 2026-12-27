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

const ROWS: usize = 240;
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
        json_bytes(&thin(rows.map_err(refusal)?, ROWS))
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

struct Online {
    pve_node: String,
    version: Option<String>,
}

/// A node that is off is not contacted: the page would only wait.
async fn online(state: &AppState, id: i64) -> Result<(PveClient, Online), ApiError> {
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
    };
    Ok((state.nodes.client(id).await?, node))
}

fn refusal(error: PveError) -> ApiError {
    match error {
        PveError::Forbidden(message) => {
            ApiError::new(StatusCode::FORBIDDEN, "missing_privilege", message)
        }
        error => error.into(),
    }
}

fn invalid(_: QueryRejection) -> ApiError {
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

fn shorten(message: &mut String) {
    if let Some((end, _)) = message.char_indices().nth(MESSAGE_LENGTH) {
        message.truncate(end);
        message.push('…');
    }
}

/// Averages the rows in at most `most` equal slots of time. A slot without values stays empty.
fn thin(rows: Vec<Sample>, most: usize) -> Vec<Sample> {
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return rows;
    };
    if rows.len() <= most {
        return rows;
    }
    let start = first.time;
    let slot = (last.time - start) / most as i64 + 1;
    rows.chunk_by(|a, b| (a.time - start) / slot == (b.time - start) / slot)
        .map(|rows| {
            let average = |pick: fn(&Sample) -> Option<f64>| {
                let values: Vec<_> = rows.iter().filter_map(pick).collect();
                (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
            };
            Sample {
                time: rows[0].time,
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
