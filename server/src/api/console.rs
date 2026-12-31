//! The console of a guest, for the page that shows it.

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::{OriginalUri, Path, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};

use super::auth::same_origin;
use super::reads::{online, refusal};
use super::{Admin, ApiError};
use crate::AppState;
use crate::console;
use crate::jobs::JobError;

/// The longest message from a browser. Longer ones close the console.
const MESSAGE: usize = 1024 * 1024;

/// Without an upgrade it only says whether the console can open: a browser does not
/// show its page why a WebSocket was refused.
pub async fn open(
    Admin(session): Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let asks_upgrade = headers.contains_key(header::UPGRADE);
    // A page of another site can open a WebSocket, and the browser adds the cookie.
    if asks_upgrade {
        same_origin(&uri, &headers)?;
    }
    let guest = state.guests.get(id, vmid)?.status;
    let (client, node) = online(&state, id).await?;
    if !guest.running {
        return Err(JobError::NotRunning.into());
    }
    if node.lacks_console {
        // It can still have it on this guest alone.
        let permissions = client.permissions().await?;
        if !permissions.has(&format!("/vms/{vmid}"), "VM.Console") {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "missing_privilege",
                "The token lacks VM.Console",
            ));
        }
    }
    if !asks_upgrade {
        if state.consoles.is_full() {
            return Err(too_many());
        }
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let upgrade = upgrade.map_err(not_upgraded)?;
    let place = state.consoles.enter().ok_or_else(too_many)?;
    let upgrade = upgrade.max_message_size(MESSAGE).max_frame_size(MESSAGE);
    Ok(upgrade.on_upgrade(async move |browser| {
        let _place = place;
        match client.open_console(&node.pve_node, guest.id()).await {
            Ok(opened) => console::relay(state, session.token_hash, opened, browser).await,
            Err(error) => console::refuse(browser, refusal(error)).await,
        }
    }))
}

pub(super) fn too_many() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "too_many_consoles",
        "Too many consoles are open. Close one first",
    )
}

pub(super) fn not_upgraded(rejection: WebSocketUpgradeRejection) -> ApiError {
    ApiError::new(
        rejection.status(),
        "invalid_request",
        "The request is not valid",
    )
}
