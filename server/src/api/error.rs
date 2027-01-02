use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::dashboard::DashboardError;
use crate::gateway::TokenError;
use crate::guest_store::GuestNotFound;
use crate::jobs::JobError;
use crate::nodes::SaveError;
use crate::power::PowerError;
use crate::pve::PveError;
use crate::root::RootError;
use crate::upgrade::UpgradeError;
use crate::views::ViewError;

/// Every API error reaches the browser as `{"error": {"code", "message"}}`.
#[derive(Clone, Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub retry_after: Option<i64>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            code,
            message: message.into(),
            retry_after: None,
        }
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> ApiError {
        if let Some(error) = error.downcast_ref::<PveError>() {
            return error.clone().into();
        }
        if let Some(error) = error.downcast_ref::<PowerError>() {
            return error.into();
        }
        if error.is::<GuestNotFound>() {
            return GuestNotFound.into();
        }
        if let Some(error) = error.downcast_ref::<JobError>() {
            return error.into();
        }
        if let Some(error) = error.downcast_ref::<RootError>() {
            return error.into();
        }
        if let Some(error) = error.downcast_ref::<UpgradeError>() {
            return error.into();
        }
        if let Some(error) = error.downcast_ref::<DashboardError>() {
            return error.into();
        }
        if let Some(error) = error.downcast_ref::<ViewError>() {
            return error.into();
        }
        if let Some(error) = error.downcast_ref::<SaveError>() {
            let (status, code) = match error {
                SaveError::NameTaken => (StatusCode::CONFLICT, "name_taken"),
                SaveError::AddressTaken => (StatusCode::CONFLICT, "address_taken"),
                SaveError::PrefixTaken => (StatusCode::CONFLICT, "prefix_taken"),
                SaveError::ApiNameTaken => (StatusCode::CONFLICT, "api_name_taken"),
                SaveError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            };
            return ApiError::new(status, code, error.to_string());
        }
        if let Some(error) = error.downcast_ref::<TokenError>() {
            let (status, code) = match error {
                TokenError::NameTaken => (StatusCode::CONFLICT, "token_name_taken"),
                TokenError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            };
            return ApiError::new(status, code, error.to_string());
        }
        tracing::error!("{error:#}");
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Internal error. The service log has the details",
        )
    }
}

impl From<PveError> for ApiError {
    fn from(error: PveError) -> ApiError {
        let (status, code) = match error {
            PveError::Unreachable(_) => (StatusCode::BAD_GATEWAY, "unreachable"),
            PveError::FingerprintMismatch { .. } => (StatusCode::CONFLICT, "fingerprint_changed"),
            // Not 401, which tells the browser to log in to Rookery.
            PveError::Unauthorized => (StatusCode::BAD_GATEWAY, "token_refused"),
            PveError::Forbidden(_) => (StatusCode::FORBIDDEN, "proxmox_forbidden"),
            PveError::Api { .. } => (StatusCode::BAD_GATEWAY, "proxmox_error"),
            PveError::Invalid(_) => (StatusCode::BAD_GATEWAY, "invalid_answer"),
        };
        ApiError::new(status, code, error.to_string())
    }
}

impl From<&RootError> for ApiError {
    fn from(error: &RootError) -> ApiError {
        // Not 401, which tells the browser to log in to Rookery.
        let (status, code) = match error {
            RootError::PasswordNeeded => (StatusCode::FORBIDDEN, "root_password_needed"),
            RootError::WrongPassword => (StatusCode::FORBIDDEN, "root_password_wrong"),
            RootError::CodeNeeded => (StatusCode::FORBIDDEN, "root_code_needed"),
            RootError::WrongCode => (StatusCode::FORBIDDEN, "root_code_wrong"),
            RootError::CodesStopped => (StatusCode::CONFLICT, "root_codes_stopped"),
            RootError::OnlyHardwareKeys => (StatusCode::CONFLICT, "root_other_factor"),
            RootError::Wait(_) => (StatusCode::TOO_MANY_REQUESTS, "too_many_attempts"),
        };
        let mut answer = ApiError::new(status, code, error.to_string());
        if let RootError::Wait(seconds) = error {
            answer.retry_after = Some(*seconds);
        }
        answer
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = json!({ "error": { "code": self.code, "message": self.message } });
        let retry = self
            .retry_after
            .map(|seconds| [(header::RETRY_AFTER, seconds.to_string())]);
        (self.status, retry, Json(body)).into_response()
    }
}

/// A JSON request body whose errors have the same shape as all the others.
pub struct Body<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Body<T>, ApiError> {
        let result: Result<Json<T>, JsonRejection> = Json::from_request(request, state).await;
        // The rejection text can quote the body, which may hold a password.
        result.map(|Json(body)| Body(body)).map_err(|rejection| {
            ApiError::new(
                rejection.status(),
                "invalid_request",
                "The request is not valid",
            )
        })
    }
}
