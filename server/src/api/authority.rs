//! The certificate of a private authority that new containers can trust.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::authority::{self, Authority, AuthorityError};

pub async fn get(
    _: Admin,
    State(state): State<AppState>,
) -> Result<Json<Option<Authority>>, ApiError> {
    let text = state.settings.authority().await?;
    // It was checked when it came. Now it may have expired, and the page says so by its date.
    Ok(Json(text.and_then(|text| authority::read(&text, 0).ok())))
}

#[derive(Deserialize)]
pub struct Pasted {
    text: String,
}

pub async fn save(
    _: Admin,
    State(state): State<AppState>,
    Body(Pasted { text }): Body<Pasted>,
) -> Result<Json<Authority>, ApiError> {
    let found = authority::read(&text, state.clock.now())?;
    state.settings.save_authority(Some(&found.pem)).await?;
    tracing::info!("new certificate of an authority: {}", found.fingerprint);
    Ok(Json(found))
}

pub async fn remove(_: Admin, State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    state.settings.save_authority(None).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl From<AuthorityError> for ApiError {
    fn from(error: AuthorityError) -> ApiError {
        let (status, code) = match error {
            AuthorityError::PrivateKey => (StatusCode::UNPROCESSABLE_ENTITY, "authority_key"),
            AuthorityError::NotOne => (StatusCode::UNPROCESSABLE_ENTITY, "authority_not_one"),
            AuthorityError::NotAuthority => (StatusCode::UNPROCESSABLE_ENTITY, "authority_other"),
            AuthorityError::Expired => (StatusCode::UNPROCESSABLE_ENTITY, "authority_expired"),
        };
        ApiError::new(status, code, error.to_string())
    }
}
