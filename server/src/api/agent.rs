//! What the agents in the guests call. Nothing here reads a cookie.

use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use serde::Serialize;

use super::auth::begin_attempt;
use super::{Admin, ApiError};
use crate::AppState;
use crate::agents::protocol::{clean_output, read_report, read_result};
use crate::agents::{Place, Task, Unknown, has_card, own_address};
use crate::jobs::{Action, JobError};

/// Every network card of the machine, in each call. A copy of a guest has the key too, and
/// other cards.
const CARDS: &str = "x-rookery-cards";
const OTHER_MACHINE: &str = "agent_other_machine";

/// Proof that the request comes from the agent of this guest.
pub struct Agent(pub Place);

impl FromRequestParts<AppState> for Agent {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Agent, ApiError> {
        let header = parts.headers.get(header::AUTHORIZATION);
        let key = header.and_then(|value| value.to_str().ok());
        let key = key.and_then(|value| value.strip_prefix("Bearer "));
        let key = key.unwrap_or_default();
        let place = find(state, key)?;
        let now = state.clock.now();
        if let Err(error) = check_cards(state, place, &parts.headers).await {
            if error.code == OTHER_MACHINE {
                state.agents.saw_copy(place, now);
            }
            return Err(error);
        }
        // That look may have found another guest in its place.
        let place = find(state, key)?;
        state.agents.saw(place, now);
        Ok(Agent(place))
    }
}

fn find(state: &AppState, key: &str) -> Result<Place, ApiError> {
    state.agents.find(key).map_err(|unknown| match unknown {
        Unknown::Key => {
            let text = "No guest has this key";
            ApiError::new(StatusCode::UNAUTHORIZED, "agent_key", text)
        }
        Unknown::Wait => wait(),
    })
}

fn wait() -> ApiError {
    let text = "This guest is not known for sure yet. Try again later";
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "agent_wait", text)
}

async fn check_cards(state: &AppState, place: Place, headers: &HeaderMap) -> Result<(), ApiError> {
    let cards = headers.get(CARDS).and_then(|value| value.to_str().ok());
    let cards = cards.unwrap_or_default();
    let guest = state.guests.get(place.0, place.1).map_err(|_| wait())?;
    if has_card(&guest, cards) == Some(true) {
        return Ok(());
    }
    // A card may have been changed after the last look.
    if state.agents.may_look(place, state.clock.now()) {
        state.poller.read_addresses_of(place.0, &guest.status).await;
    }
    let guest = state.guests.get(place.0, place.1).map_err(|_| wait())?;
    match has_card(&guest, cards) {
        Some(true) => Ok(()),
        None => Err(wait()),
        Some(false) => {
            let text = "This machine is not the guest that the code or the key was made for";
            Err(ApiError::new(StatusCode::FORBIDDEN, OTHER_MACHINE, text))
        }
    }
}

pub async fn join(
    State(state): State<AppState>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<String, ApiError> {
    begin_attempt(&state, client)?;
    let refused = || {
        let text = "The code is wrong, used or too old. Ask Rookery for another one";
        ApiError::new(StatusCode::FORBIDDEN, "agent_code", text)
    };
    let text = String::from_utf8_lossy(&body);
    let code = text.lines().find_map(|line| line.strip_prefix("code\t"));
    let code = code.ok_or_else(refused)?;
    let now = state.clock.now();
    let place = state.agents.invited(code, now).ok_or_else(refused)?;
    check_cards(&state, place, &headers).await?;
    state.agents.invited(code, now).ok_or_else(refused)?;
    let key = state.agents.join(code, now).await?.ok_or_else(refused)?;
    // Not before: a code is good for many tries in the wrong machine.
    state.auth.attempt_succeeded(client.ip());
    tracing::info!(
        "the agent of guest {} of server {} joined",
        place.1,
        place.0
    );
    Ok(format!("key\t{key}\n"))
}

pub async fn report(
    State(state): State<AppState>,
    Agent(place): Agent,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let report = read_report(&String::from_utf8_lossy(&body));
    let now = state.clock.now();
    state.agents.set_report(place, report, now).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The script that the user runs in the guest. It has no secret.
pub async fn script() -> &'static str {
    include_str!("../../../agent/rookery-agent")
}

pub async fn ask(State(state): State<AppState>, Agent(place): Agent) -> Result<String, ApiError> {
    if let Some((number, source)) = state.jobs.take_update(place).await? {
        return Ok(format!("update {number} {source}\n"));
    }
    Ok(match state.agents.take(place, state.clock.now()) {
        Task::Nothing => "nothing\n".to_owned(),
        Task::Check => "check\n".to_owned(),
    })
}

pub async fn progress(
    State(state): State<AppState>,
    Path(number): Path<i64>,
    Agent(place): Agent,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let output = clean_output(&String::from_utf8_lossy(&body));
    state.jobs.set_progress(place, number, output).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Also what nobody waits for is accepted, or the agent would send it for ever.
pub async fn result(
    State(state): State<AppState>,
    Path(number): Path<i64>,
    Agent(place): Agent,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let result = read_result(&String::from_utf8_lossy(&body));
    state.jobs.set_result(place, number, result).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Invitation {
    code: String,
    expires: i64,
    pin: String,
    /// Where the guests of this node reach Rookery. Missing if they cannot.
    address: Option<String>,
    port: u16,
}

pub async fn invite(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
) -> Result<Json<Invitation>, ApiError> {
    let guest = state.guests.get(id, vmid)?;
    if !guest.can_have_agent {
        let text = "The agent works on Debian and Ubuntu";
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "agent_not_supported",
            text,
        ));
    }
    if state.guests.identity(id, vmid).is_none() {
        state.poller.read_addresses_of(id, &guest.status).await;
    }
    // After a restart the guest must have the same identity, or its key would end.
    state.guests.save(id).await?;
    let invited = state.agents.invite((id, vmid), state.clock.now())?;
    let (code, expires) = invited.ok_or_else(wait)?;
    let served = state.served.get().ok_or_else(wait)?;
    let node = state.nodes.get(id).await?;
    let address = match node {
        Some(node) => own_address(state.config.listen.ip(), &node.host, node.port).await,
        None => None,
    };
    Ok(Json(Invitation {
        code,
        expires,
        pin: served.pin.clone(),
        address: address.map(|ip| ip.to_string()),
        port: served.port,
    }))
}

pub async fn remove(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
) -> Result<StatusCode, ApiError> {
    if state.jobs.is_updating(id, Some(vmid)) {
        return Err((&JobError::Busy(Action::Update)).into());
    }
    state.agents.remove((id, vmid)).await?;
    Ok(StatusCode::NO_CONTENT)
}
