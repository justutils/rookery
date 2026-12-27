//! The snapshots of a guest.

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};

use super::jobs::{Accepted, accepted};
use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::jobs::{self, JobError, SnapshotRequest};
use crate::pve::Snapshot;

#[derive(Serialize)]
pub struct Snapshots {
    /// Whether the storage of the guest can make them.
    supported: bool,
    snapshots: Vec<Snapshot>,
}

#[derive(Deserialize)]
pub struct NewSnapshot {
    name: String,
    description: String,
    memory: bool,
}

pub async fn list(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
) -> Result<Json<Snapshots>, ApiError> {
    let guest = state.guests.get(id, vmid)?.status.id();
    let node = state.poller.online_node(id).ok_or(JobError::NodeOff)?;
    let client = state.nodes.client(id).await?;
    let (supported, snapshots) = tokio::try_join!(
        client.can_snapshot(&node, guest),
        client.snapshots(&node, guest)
    )?;
    Ok(Json(Snapshots {
        supported,
        snapshots,
    }))
}

pub async fn create(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
    Body(new): Body<NewSnapshot>,
) -> Accepted {
    let request = SnapshotRequest::Create {
        description: new.description,
        memory: new.memory,
    };
    send(state, id, vmid, new.name, request).await
}

pub async fn roll_back(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid, name)): Path<(i64, u32, String)>,
) -> Accepted {
    send(state, id, vmid, name, SnapshotRequest::RollBack).await
}

pub async fn delete(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid, name)): Path<(i64, u32, String)>,
) -> Accepted {
    send(state, id, vmid, name, SnapshotRequest::Delete).await
}

async fn send(
    state: AppState,
    id: i64,
    vmid: u32,
    name: String,
    request: SnapshotRequest,
) -> Accepted {
    let action = async move { jobs::snapshot(&state, id, vmid, name, request).await };
    accepted(tokio::spawn(action).await)
}
