//! First start, login and the check that every other route goes through.

use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiError, Body};
use crate::AppState;
use crate::auth::{self, MIN_PASSWORD_CHARS, Session};

const COOKIE: &str = "__Host-rookery";
/// The longest that browsers allow. The server decides when a session ends.
const COOKIE_SECONDS: u32 = 400 * 24 * 60 * 60;

/// Proof that the request comes from the administrator. Requests that change
/// something also need the CSRF token and the console's own origin.
pub struct Admin(pub Session);

impl FromRequestParts<AppState> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Admin, ApiError> {
        let session = current_session(state, &parts.headers)
            .await?
            .ok_or_else(|| {
                ApiError::new(StatusCode::UNAUTHORIZED, "login_required", "Log in first")
            })?;
        if parts.method != Method::GET && parts.method != Method::HEAD {
            same_origin(&parts.uri, &parts.headers)?;
            let csrf = parts.headers.get("x-csrf-token");
            if csrf.is_none_or(|value| value.as_bytes() != session.csrf.as_bytes()) {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "csrf",
                    "The page is out of date. Reload it",
                ));
            }
        }
        Ok(Admin(session))
    }
}

pub async fn session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let configured = auth::is_configured(&state.db).await?;
    Ok(Json(match current_session(&state, &headers).await? {
        Some(session) => {
            json!({ "configured": configured, "authenticated": true, "csrf": session.csrf })
        }
        None => json!({ "configured": configured, "authenticated": false }),
    }))
}

#[derive(Deserialize)]
pub struct Setup {
    code: String,
    password: String,
}

pub async fn setup(
    State(state): State<AppState>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    Body(body): Body<Setup>,
) -> Result<Response, ApiError> {
    same_origin(&uri, &headers)?;
    let already_done = || {
        ApiError::new(
            StatusCode::CONFLICT,
            "already_configured",
            "A password exists already. Log in with it",
        )
    };
    if auth::is_configured(&state.db).await? {
        return Err(already_done());
    }
    begin_attempt(&state, client)?;
    if !state.auth.is_setup_code(&body.code) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong_code",
            "The code is wrong. The service log shows the current one",
        ));
    }
    state.auth.attempt_succeeded(client.ip());
    if body.password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "short_password",
            format!("Use at least {MIN_PASSWORD_CHARS} characters"),
        ));
    }
    if !state
        .auth
        .set_first_password(&state.db, body.password)
        .await?
    {
        return Err(already_done());
    }
    tracing::info!("the administrator password was set");
    open_session(&state).await
}

#[derive(Deserialize)]
pub struct Login {
    password: String,
}

pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    Body(body): Body<Login>,
) -> Result<Response, ApiError> {
    same_origin(&uri, &headers)?;
    confirm_password(&state, client, body.password).await?;
    open_session(&state).await
}

/// Checks the administrator's password. Wrong ones slow down their sender.
pub async fn confirm_password(
    state: &AppState,
    client: SocketAddr,
    password: String,
) -> Result<(), ApiError> {
    begin_attempt(state, client)?;
    if !state.auth.is_password(&state.db, password).await? {
        tracing::warn!("wrong password from {}", client.ip());
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong_password",
            "The password is wrong",
        ));
    }
    state.auth.attempt_succeeded(client.ip());
    Ok(())
}

pub async fn logout(
    State(state): State<AppState>,
    Admin(session): Admin,
) -> Result<Response, ApiError> {
    auth::close_session(&state.db, session.token_hash).await?;
    Ok(set_cookie("", 0))
}

async fn open_session(state: &AppState) -> Result<Response, ApiError> {
    let token = auth::open_session(&state.db, state.clock.now()).await?;
    Ok(set_cookie(&token, COOKIE_SECONDS))
}

fn set_cookie(token: &str, max_age: u32) -> Response {
    let cookie =
        format!("{COOKIE}={token}; Path=/; Max-Age={max_age}; Secure; HttpOnly; SameSite=Strict");
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

async fn current_session(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<Session>, ApiError> {
    let token = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(name, value)| (name == COOKIE).then_some(value));
    match token {
        Some(token) => Ok(auth::find_session(&state.db, token, state.clock.now()).await?),
        None => Ok(None),
    }
}

/// Whether the request comes from a page of this console. No page can change these headers.
pub(super) fn same_origin(uri: &Uri, headers: &HeaderMap) -> Result<(), ApiError> {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let origin = text(header::ORIGIN).and_then(|origin| origin.strip_prefix("https://"));
    // HTTP/2 sends the host as part of the address, HTTP/1.1 in a header.
    let host = uri.authority().map(|host| host.as_str());
    let host = host.or_else(|| text(header::HOST));
    // A reverse proxy may change the host. The browser compares the addresses that it sees.
    let same = match headers.get("sec-fetch-site") {
        Some(site) => site == "same-origin",
        None => {
            let public = headers.get("x-forwarded-host");
            let public = public.and_then(|value| value.to_str().ok());
            origin.is_some() && (origin == host || origin == public)
        }
    };
    if same {
        return Ok(());
    }
    Err(ApiError::new(
        StatusCode::FORBIDDEN,
        "wrong_origin",
        "The request does not come from this console",
    ))
}

pub(super) fn begin_attempt(state: &AppState, client: SocketAddr) -> Result<(), ApiError> {
    state
        .auth
        .begin_attempt(client.ip(), state.clock.now())
        .map_err(|seconds| {
            let mut error = ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_attempts",
                format!("Too many attempts. Wait {seconds} seconds"),
            );
            error.retry_after = Some(seconds);
            error
        })
}
