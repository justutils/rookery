use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::views::{Page, View, ViewError};

#[derive(Deserialize)]
pub struct NewView {
    name: String,
    page: Page,
    query: String,
}

#[derive(Deserialize)]
pub struct ViewChange {
    name: String,
    query: String,
}

pub async fn list(_: Admin, State(state): State<AppState>) -> Result<Json<Vec<View>>, ApiError> {
    Ok(Json(state.views.list().await?))
}

pub async fn create(
    _: Admin,
    State(state): State<AppState>,
    Body(new): Body<NewView>,
) -> Result<(StatusCode, Json<View>), ApiError> {
    let view = state.views.insert(&new.name, new.page, &new.query).await?;
    Ok((StatusCode::CREATED, Json(view)))
}

pub async fn update(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Body(change): Body<ViewChange>,
) -> Result<Json<Vec<View>>, ApiError> {
    state.views.update(id, &change.name, &change.query).await?;
    Ok(Json(state.views.list().await?))
}

pub async fn remove(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.views.delete(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl From<&ViewError> for ApiError {
    fn from(error: &ViewError) -> ApiError {
        let (status, code) = match error {
            ViewError::Exists => (StatusCode::CONFLICT, "view_exists"),
            ViewError::TooMany => (StatusCode::CONFLICT, "too_many_views"),
            ViewError::NotFound => (StatusCode::NOT_FOUND, "no_view"),
            ViewError::Invalid => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_view"),
        };
        ApiError::new(status, code, error.to_string())
    }
}
