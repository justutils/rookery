//! The configuration of a guest.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::jobs::{Accepted, accepted};
use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::create::Grow;
use crate::guest_disks::{self, DiskView, NewDisk};
use crate::guest_networks::{self, Card};
use crate::guest_settings::{self, Field, Settings, Wrong};
use crate::jobs::{self, DiskChange, JobError};
use crate::pve::{GuestId, PveClient, PveError};

#[derive(Serialize)]
pub struct Configuration {
    digest: String,
    settings: Settings,
    /// The options that wait for a restart, as Proxmox calls them.
    pending: Vec<String>,
    sockets: Option<u32>,
    disks: Vec<DiskView>,
    networks: Vec<Card>,
}

#[derive(Deserialize)]
pub struct Change {
    /// Of the configuration that the page showed.
    digest: String,
    settings: Settings,
}

#[derive(Deserialize)]
pub struct Revert {
    digest: String,
    field: Field,
}

pub async fn get(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
) -> Result<Json<Configuration>, ApiError> {
    let (client, node, guest) = open(&state, id, vmid).await?;
    Ok(Json(read(&client, &node, guest).await?))
}

pub async fn save(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
    Body(change): Body<Change>,
) -> Result<Json<Configuration>, ApiError> {
    let (client, node, guest) = open(&state, id, vmid).await?;
    let config = client.guest_config(&node, guest).await?;
    if config.digest != change.digest {
        return Err(changed_elsewhere());
    }
    let before = guest_settings::settings(guest, &config);
    guest_settings::check(&before, &change.settings)?;
    let (set, delete) = guest_settings::changes(guest, &before, &change.settings);
    if !set.is_empty() || !delete.is_empty() {
        client
            .save_guest_config(&node, guest, &set, &delete, &change.digest)
            .await
            .map_err(refusal)?;
        let names: Vec<_> = set.iter().map(|(name, _)| name).chain(&delete).collect();
        tracing::info!("guest {vmid}: changed {names:?}");
        // The name and the tags are in the list too.
        let _ = state.poller.read_guests(id).await;
    }
    Ok(Json(read(&client, &node, guest).await?))
}

/// Cancels a change that waits for a restart.
pub async fn revert(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
    Body(Revert { digest, field }): Body<Revert>,
) -> Result<Json<Configuration>, ApiError> {
    let (client, node, guest) = open(&state, id, vmid).await?;
    let found = read(&client, &node, guest).await?;
    if found.digest != digest {
        return Err(changed_elsewhere());
    }
    let mut waiting = found.pending.clone();
    waiting.retain(|option| field.options().contains(&option.as_str()));
    if waiting.is_empty() {
        return Ok(Json(found));
    }
    client
        .revert_guest_config(&node, guest, &waiting, &digest)
        .await
        .map_err(refusal)?;
    tracing::info!("guest {vmid}: cancelled the changes of {waiting:?}");
    let _ = state.poller.read_guests(id).await;
    Ok(Json(read(&client, &node, guest).await?))
}

#[derive(Deserialize)]
pub struct AddDisk {
    #[serde(flatten)]
    disk: NewDisk,
    digest: String,
}

pub async fn add_disk(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid)): Path<(i64, u32)>,
    Body(AddDisk { disk, digest }): Body<AddDisk>,
) -> Accepted {
    let change = DiskChange::Add(disk);
    let action = async move { jobs::change_disk(&state, id, vmid, change, digest).await };
    accepted(tokio::spawn(action).await)
}

#[derive(Deserialize)]
pub struct GrowDisk {
    gib: u32,
    digest: String,
}

pub async fn grow_disk(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid, disk)): Path<(i64, u32, String)>,
    Body(GrowDisk { gib, digest }): Body<GrowDisk>,
) -> Accepted {
    let change = DiskChange::Grow(Grow { disk, gib });
    let action = async move { jobs::change_disk(&state, id, vmid, change, digest).await };
    accepted(tokio::spawn(action).await)
}

#[derive(Deserialize)]
pub struct ChangeCard {
    #[serde(flatten)]
    card: Card,
    digest: String,
}

pub async fn save_card(
    _: Admin,
    State(state): State<AppState>,
    Path((id, vmid, name)): Path<(i64, u32, String)>,
    Body(ChangeCard { mut card, digest }): Body<ChangeCard>,
) -> Result<Json<Configuration>, ApiError> {
    let (client, node, guest) = open(&state, id, vmid).await?;
    let config = client.guest_config(&node, guest).await?;
    let mut cards = guest_networks::cards(guest.kind, &config).into_iter();
    let known = cards.any(|card| card.name == name);
    let old = config.values.get(&name).filter(|_| known);
    let Some(old) = old.filter(|_| config.digest == digest) else {
        return Err(changed_elsewhere());
    };
    card.name = name;
    let new = guest_networks::change(guest.kind, old, &card).map_err(JobError::Invalid)?;
    if new != *old {
        let set = [(card.name.clone(), new)];
        client
            .save_guest_config(&node, guest, &set, &[], &digest)
            .await
            .map_err(refusal)?;
        tracing::info!("guest {vmid}: changed {:?}", card.name);
        let _ = state.poller.read_guests(id).await;
    }
    Ok(Json(read(&client, &node, guest).await?))
}

async fn open(
    state: &AppState,
    id: i64,
    vmid: u32,
) -> Result<(PveClient, String, GuestId), ApiError> {
    let guest = state.guests.get(id, vmid)?.status.id();
    let node = state.poller.online_node(id).ok_or(JobError::NodeOff)?;
    Ok((state.nodes.client(id).await?, node, guest))
}

async fn read(client: &PveClient, node: &str, guest: GuestId) -> Result<Configuration, PveError> {
    let (config, pending) = tokio::try_join!(
        client.guest_config(node, guest),
        client.pending(node, guest)
    )?;
    Ok(Configuration {
        settings: guest_settings::settings(guest, &config),
        sockets: guest_settings::sockets(guest, &config),
        disks: guest_disks::disks(&config),
        networks: guest_networks::cards(guest.kind, &config),
        pending,
        digest: config.digest,
    })
}

/// Someone can still change it between the check and the request.
fn refusal(error: PveError) -> ApiError {
    match &error {
        PveError::Api { message, .. } if message.contains("detected modified configuration") => {
            changed_elsewhere()
        }
        _ => error.into(),
    }
}

fn changed_elsewhere() -> ApiError {
    JobError::ConfigChanged.into()
}

impl From<Wrong> for ApiError {
    fn from(wrong: Wrong) -> ApiError {
        let (code, text) = match wrong {
            Wrong::Name => ("guest_name", "This name is not valid"),
            Wrong::Cores => ("guest_cores", "A guest needs at least one core"),
            Wrong::Memory => ("guest_memory", "A guest needs at least 16 MiB of RAM"),
            Wrong::Tags => ("guest_tags", "A tag is not valid"),
        };
        ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, text)
    }
}
