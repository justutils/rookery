use axum::Json;
use axum::extract::State;
use serde_json::Value;

use super::{Admin, ApiError};
use crate::AppState;

/// Every pending package. Pages that only count them use the events.
pub async fn list(_: Admin, State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let updates = state.poller.updates();
    let list: Vec<_> = updates.iter().map(|updates| &**updates).collect();
    Ok(Json(
        serde_json::to_value(list).map_err(anyhow::Error::from)?,
    ))
}
