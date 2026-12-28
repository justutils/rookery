//! The page of the API tokens.

use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use super::auth::confirm_password;
use super::{Admin, ApiError, Body, nodes};
use crate::AppState;
use crate::gateway::{Grant, Place, Privilege, Token, is_token_name};

#[derive(Deserialize)]
pub struct TokenInput {
    name: String,
    expires_at: Option<i64>,
    grants: Vec<GrantInput>,
    password: String,
}

/// Without a node it is for all of them. Without a guest it is for the whole node.
#[derive(Deserialize)]
struct GrantInput {
    node_id: Option<i64>,
    vmid: Option<u32>,
    privileges: Vec<String>,
    /// It was there before, so it is for the guest that it was for.
    #[serde(default)]
    kept: bool,
}

pub async fn list(_: Admin, State(state): State<AppState>) -> Json<Value> {
    let tokens = state.tokens.list();
    let tokens: Vec<_> = tokens.iter().map(|one| one.view(&state.guests)).collect();
    let privileges = Privilege::ALL.map(|one| json!({ "name": one, "open": one.is_open() }));
    Json(
        json!({ "tokens": tokens, "privileges": privileges.as_slice(), "port": state.api_port.get() }),
    )
}

/// What the tokens did, the latest first.
pub async fn actions(
    _: Admin,
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::gateway::Entry>>, ApiError> {
    Ok(Json(state.record.list().await?))
}

pub async fn create(
    _: Admin,
    State(state): State<AppState>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    Body(input): Body<TokenInput>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if !is_token_name(&input.name) {
        return Err(refused(
            "invalid_name",
            "Start with a letter, then use letters, digits, dots, hyphens and underscores",
        ));
    }
    let grants = read(&state, &input, None).await?;
    confirm_password(&state, client, input.password).await?;
    let now = state.clock.now();
    let created = state
        .tokens
        .create(input.name, input.expires_at, grants, now);
    let (token, secret) = created.await?;
    tracing::info!("API token {} created", token.full_name());
    let answer = json!({ "token": token.view(&state.guests), "secret": secret });
    Ok((StatusCode::CREATED, Json(answer)))
}

/// Asks for the password too: it can give more power to a token that is in use.
pub async fn update(
    _: Admin,
    State(state): State<AppState>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    Path(id): Path<i64>,
    Body(input): Body<TokenInput>,
) -> Result<Json<Value>, ApiError> {
    let tokens = state.tokens.list();
    let old = tokens.iter().find(|token| token.id == id);
    let grants = read(&state, &input, old).await?;
    confirm_password(&state, client, input.password).await?;
    let token = state.tokens.update(id, input.expires_at, grants).await?;
    tracing::info!("API token {} changed", token.full_name());
    Ok(Json(json!({ "token": token.view(&state.guests) })))
}

pub async fn revoke(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let token = state.tokens.revoke(id).await?;
    tracing::info!("API token {} revoked", token.full_name());
    Ok(StatusCode::NO_CONTENT)
}

/// The permissions of a request, if all of them can be given.
async fn read(
    state: &AppState,
    input: &TokenInput,
    old: Option<&Token>,
) -> Result<Vec<Grant>, ApiError> {
    if input.expires_at.is_some_and(|end| end <= state.clock.now()) {
        return Err(refused("invalid_expiry", "Choose a day in the future"));
    }
    let empty = input.grants.iter().any(|one| one.privileges.is_empty());
    if input.grants.is_empty() || empty {
        return Err(refused("no_permission", "Choose at least one permission"));
    }
    let mut grants = Vec::new();
    for grant in &input.grants {
        let mut privileges = Vec::new();
        for name in &grant.privileges {
            let open = Privilege::from_name(name).filter(|one| one.is_open());
            privileges.push(open.ok_or_else(|| {
                refused("closed_privilege", "This privilege cannot be given yet")
            })?);
        }
        privileges.sort_unstable();
        privileges.dedup();
        let place = match (grant.node_id, grant.vmid) {
            (None, None) => Place::Everywhere,
            (Some(id), None) => Place::Node(nodes::find(state, id).await?.id),
            (Some(node_id), Some(vmid)) => {
                if privileges.iter().any(|one| !one.name().starts_with("VM.")) {
                    return Err(refused(
                        "not_for_a_guest",
                        "For one guest, only the privileges of the group VM work",
                    ));
                }
                let guest = state.guests.identity(node_id, vmid);
                let guest = guest.filter(|identity| {
                    let mut before = old.iter().flat_map(|token| &token.grants);
                    let place = Place::Guest {
                        node_id,
                        vmid,
                        identity: *identity,
                    };
                    !grant.kept || before.any(|grant| grant.place == place)
                });
                let identity = guest.ok_or(crate::guest_store::GuestNotFound)?;
                Place::Guest {
                    node_id,
                    vmid,
                    identity,
                }
            }
            (None, Some(_)) => {
                return Err(refused(
                    "invalid_request",
                    "The server of the guest is missing",
                ));
            }
        };
        grants.push(Grant { place, privileges });
    }
    Ok(grants)
}

fn refused(code: &'static str, message: &str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, message)
}
