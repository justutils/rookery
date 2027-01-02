//! The notes of a node. Proxmox keeps them, and lets only root write them: the token of
//! Rookery can change nothing of a node.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::jobs::JobError;
use crate::pve::{NodeNotes, PveClient, PveError};
use crate::root::{Proof, RootError};

/// The one of Proxmox.
const LONGEST: usize = 64 * 1024;

#[derive(Serialize)]
pub struct Notes {
    text: String,
    /// Nothing for a node that never had a configuration.
    digest: Option<String>,
}

#[derive(Deserialize)]
pub struct Change {
    text: String,
    digest: Option<String>,
    #[serde(default)]
    proof: Option<Proof>,
}

pub async fn read(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Notes>, ApiError> {
    let (client, node) = open(&state, id).await?;
    Ok(Json(client.notes(&node).await?.into()))
}

/// Answers with the new notes, once they are saved.
pub async fn save(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Body(change): Body<Change>,
) -> Result<Json<Notes>, ApiError> {
    if change.text.len() > LONGEST {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "notes_too_long",
            "The notes can have up to 64 KiB",
        ));
    }
    // It ends even when the page closes, so a login never stays without its change.
    let action = async move { write(&state, id, change).await };
    let result = tokio::spawn(action).await;
    Ok(Json(result.map_err(anyhow::Error::from)??))
}

async fn write(state: &AppState, id: i64, change: Change) -> Result<Notes, ApiError> {
    let (client, node) = open(state, id).await?;
    if client.notes(&node).await?.digest != change.digest {
        return Err(changed_elsewhere());
    }
    let proof = change.proof.ok_or(&RootError::PasswordNeeded)?;
    let root = state.roots.enter(state, id, proof).await?;
    let text = change.text.trim_end();
    let saved = root.save_notes(&node, text, change.digest.as_deref()).await;
    saved.map_err(|error| match &error {
        PveError::Api { message, .. } if message.contains("detected modified configuration") => {
            changed_elsewhere()
        }
        _ => error.into(),
    })?;
    drop(root);
    tracing::info!("server {id}: root@pam changed the notes");
    Ok(client.notes(&node).await?.into())
}

async fn open(state: &AppState, id: i64) -> Result<(PveClient, String), ApiError> {
    let client = state.nodes.client(id).await?;
    let node = state.poller.online_node(id).ok_or(JobError::NodeOff)?;
    Ok((client, node))
}

fn changed_elsewhere() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "notes_changed",
        "The notes were changed elsewhere",
    )
}

impl From<NodeNotes> for Notes {
    fn from(
        NodeNotes {
            description,
            digest,
        }: NodeNotes,
    ) -> Notes {
        // Proxmox ends every line, also the last one.
        let text = description.strip_suffix('\n').unwrap_or(&description);
        Notes {
            text: text.to_owned(),
            digest,
        }
    }
}
