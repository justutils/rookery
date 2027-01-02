use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Serialize;

use super::nodes::find;
use super::{Admin, ApiError};
use crate::AppState;
use crate::guests::Label;
use crate::nodes::SaveError;
use crate::poller::{Acting, NodeView};
use crate::power::{self, PowerError};
use crate::pve::{Guest, NodeCommand};
use crate::state::Event;

type Accepted = Result<(StatusCode, Json<NodeView>), ApiError>;

pub async fn start(_: Admin, State(state): State<AppState>, Path(id): Path<i64>) -> Accepted {
    to_the_end(async move {
        let acting = act(&state, id).await?;
        let view = power::start(&state, acting).await?;
        tracing::info!("server {id}: power-on requested");
        accepted(view)
    })
    .await
}

pub async fn shutdown(_: Admin, State(state): State<AppState>, Path(id): Path<i64>) -> Accepted {
    to_the_end(async move {
        let acting = act(&state, id).await?;
        let view = power::stop(&state, acting, NodeCommand::Shutdown).await?;
        tracing::info!("server {id}: shutdown requested");
        accepted(view)
    })
    .await
}

pub async fn reboot(_: Admin, State(state): State<AppState>, Path(id): Path<i64>) -> Accepted {
    to_the_end(async move {
        let acting = act(&state, id).await?;
        let view = power::stop(&state, acting, NodeCommand::Reboot).await?;
        tracing::info!("server {id}: reboot requested");
        accepted(view)
    })
    .await
}

pub async fn dismiss(_: Admin, State(state): State<AppState>, Path(id): Path<i64>) -> Accepted {
    let mut acting = act(&state, id).await?;
    acting.apply(Event::Dismissed).await;
    accepted(acting.node_view())
}

#[derive(Serialize)]
pub struct Preview {
    /// Missing when the token cannot see every guest.
    running: Option<Vec<Running>>,
    hosts_panel: bool,
}

#[derive(Serialize)]
pub struct Running {
    #[serde(flatten)]
    guest: Guest,
    /// What the network loses.
    labels: Vec<Label>,
}

/// What a shutdown would stop.
pub async fn preview(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Preview>, ApiError> {
    let node = find(&state, id).await?;
    let client = state.nodes.client(id).await?;
    // Proxmox silently leaves out the guests that the token cannot see.
    let running = if client.permissions().await?.has("/vms", "VM.Audit") {
        let guests = client.running_guests(&node.pve_node).await?.into_iter();
        let labelled = guests.map(|guest| {
            let known = state.guests.get(id, guest.vmid);
            let labels = known.map(|view| view.labels).unwrap_or_default();
            Running { guest, labels }
        });
        Some(labelled.collect())
    } else {
        None
    };
    Ok(Json(Preview {
        running,
        hosts_panel: node.hosts_panel,
    }))
}

/// Goes on when the page closes. Otherwise Proxmox could obey a command that Rookery forgot.
async fn to_the_end(action: impl Future<Output = Accepted> + Send + 'static) -> Accepted {
    let result = tokio::spawn(action).await;
    result.map_err(|error| anyhow::Error::from(error).context("a power action stopped"))?
}

async fn act(state: &AppState, id: i64) -> Result<Acting, ApiError> {
    let acting = state.poller.act(id).await;
    acting.ok_or_else(|| anyhow::Error::from(SaveError::NotFound).into())
}

fn accepted(view: NodeView) -> Accepted {
    Ok((StatusCode::ACCEPTED, Json(view)))
}

impl From<&PowerError> for ApiError {
    fn from(error: &PowerError) -> ApiError {
        let (status, code) = match error {
            PowerError::Busy => (StatusCode::CONFLICT, "busy"),
            PowerError::AlreadyOn => (StatusCode::CONFLICT, "already_on"),
            PowerError::Updating => (StatusCode::CONFLICT, "node_updating"),
            PowerError::GuestUpdating => (StatusCode::CONFLICT, "guest_updating"),
            PowerError::NoMac => (StatusCode::UNPROCESSABLE_ENTITY, "no_mac"),
            PowerError::Network(_) => (StatusCode::BAD_GATEWAY, "wake_failed"),
        };
        ApiError::new(status, code, error.to_string())
    }
}
