use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::dashboard::{Dashboard, DashboardError, Widget};

#[derive(Deserialize)]
pub struct Layout {
    revision: u64,
    widgets: Vec<Widget>,
}

pub async fn get(_: Admin, State(state): State<AppState>) -> Result<Json<Dashboard>, ApiError> {
    Ok(Json(state.dashboard.get().await?))
}

pub async fn save(
    _: Admin,
    State(state): State<AppState>,
    Body(layout): Body<Layout>,
) -> Result<Json<Dashboard>, ApiError> {
    let saved = state.dashboard.save(layout.revision, layout.widgets);
    Ok(Json(saved.await?))
}

impl From<&DashboardError> for ApiError {
    fn from(error: &DashboardError) -> ApiError {
        let (status, code) = match error {
            DashboardError::ChangedElsewhere => (StatusCode::CONFLICT, "changed_elsewhere"),
            DashboardError::Invalid(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_dashboard"),
        };
        ApiError::new(status, code, error.to_string())
    }
}
