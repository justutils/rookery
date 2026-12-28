//! New guests: what a node offers for them, and the request.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::jobs::{Accepted, accepted};
use super::reads::{invalid, online, refusal};
use super::{Admin, ApiError, Body};
use crate::AppState;
use crate::create::{NewClone, NewContainer, NewVm, is_vm_disk};
use crate::jobs::{self, New};
use crate::pve::{
    Bridge, GuestConfig, GuestKind, Holds, Official, Outcome, PveClient, Storage, TaskState, Volume,
};
use crate::root::Proof;

#[derive(Default, Serialize)]
pub struct Options {
    free_id: Option<u32>,
    /// The storages for the disks of containers, and of VMs.
    containers: Vec<Storage>,
    vms: Vec<Storage>,
    templates: Vec<Volume>,
    images: Vec<Volume>,
    /// The storages where a template can be downloaded.
    template_storages: Vec<Storage>,
    bridges: Vec<Bridge>,
    vm_templates: Vec<VmTemplate>,
    /// Why something is missing above. The rest still counts.
    problems: Vec<String>,
}

#[derive(Serialize)]
pub struct VmTemplate {
    vmid: u32,
    name: String,
    /// It takes a user, keys and addresses.
    cloud_init: bool,
    /// The one it starts from.
    disk: Option<Disk>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Disk {
    name: String,
    /// As Proxmox writes it, for example `8G`.
    size: String,
}

pub async fn options(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Options>, ApiError> {
    let (client, node) = online(&state, id).await?;
    let node = &node.pve_node;
    let mut found = Options::default();
    let (free_id, storages, bridges, vm_templates) = tokio::join!(
        client.free_id(None),
        client.storages(node),
        client.bridges(node),
        vm_templates(&state, &client, id, node),
    );
    let mut problems = Vec::new();
    found.free_id = take(free_id.map(Some), &mut problems);
    found.bridges = take(bridges, &mut problems);
    for template in vm_templates {
        found
            .vm_templates
            .extend(take(template.map(Some), &mut problems));
    }
    let storages = take(storages, &mut problems);
    let holding = |what| -> Vec<Storage> {
        let storages = storages.iter().filter(|storage| storage.holds(what));
        storages.cloned().collect()
    };
    found.containers = holding(Holds::Containers);
    found.vms = holding(Holds::Vms);
    found.template_storages = holding(Holds::Templates);
    let images = holding(Holds::Images);
    // One that does not answer must not hide the others.
    let (templates, images) = tokio::join!(
        volumes(&client, node, &found.template_storages, Holds::Templates),
        volumes(&client, node, &images, Holds::Images),
    );
    for one in templates {
        found.templates.extend(take(one, &mut problems));
    }
    for one in images {
        found.images.extend(take(one, &mut problems));
    }
    problems.sort();
    problems.dedup();
    found.problems = problems;
    Ok(Json(found))
}

fn take<T: Default>(result: Result<T, impl ToString>, problems: &mut Vec<String>) -> T {
    result.unwrap_or_else(|error| {
        problems.push(error.to_string());
        T::default()
    })
}

async fn volumes(
    client: &PveClient,
    node: &str,
    storages: &[Storage],
    what: Holds,
) -> Vec<Result<Vec<Volume>, String>> {
    let reads = storages.iter().map(async |storage| {
        let found = client.volumes(node, &storage.name, what).await;
        found.map_err(|error| format!("{}: {error}", storage.name))
    });
    join_all(reads).await
}

async fn vm_templates(
    state: &AppState,
    client: &PveClient,
    id: i64,
    node: &str,
) -> Vec<Result<VmTemplate, String>> {
    let guests = state.guests.of_node(id).map(|node| node.guests);
    let mut templates = guests.unwrap_or_default();
    templates.retain(|guest| guest.status.template && guest.status.kind == GuestKind::Vm);
    let reads = templates.into_iter().map(async |guest| {
        let config = client.guest_config(node, guest.status.id()).await;
        let config = config.map_err(|error| format!("{}: {error}", guest.status.name))?;
        Ok(VmTemplate {
            vmid: guest.status.vmid,
            cloud_init: config.values.iter().any(|(name, value)| {
                is_vm_disk(name) && value.contains("cloudinit") && value.contains("media=cdrom")
            }),
            disk: first_disk(&config),
            name: guest.status.name,
        })
    });
    join_all(reads).await
}

/// The first one in the order of the start, or else in the order of the names.
fn first_disk(config: &GuestConfig) -> Option<Disk> {
    let disks: BTreeMap<&str, &str> = config
        .values
        .iter()
        .filter(|(name, value)| is_vm_disk(name) && !value.contains("media=cdrom"))
        .filter_map(|(name, value)| {
            let size = value.split(',').find_map(|part| part.strip_prefix("size="));
            Some((name.as_str(), size?))
        })
        .collect();
    let order = config.values.get("boot")?.strip_prefix("order=");
    let mut order = order.unwrap_or_default().split(';');
    let first = order.find_map(|name| disks.get_key_value(name));
    let (name, size) = first.or_else(|| disks.first_key_value())?;
    Some(Disk {
        name: (*name).to_owned(),
        size: (*size).to_owned(),
    })
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NewGuest {
    Container(NewContainer),
    Vm(NewVm),
    Clone(NewClone),
}

#[derive(Deserialize)]
pub struct Creation {
    #[serde(flatten)]
    new: NewGuest,
    #[serde(default)]
    proof: Option<Proof>,
}

pub async fn create(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Body(Creation { new, proof }): Body<Creation>,
) -> Accepted {
    let new = match new {
        NewGuest::Container(new) => New::Container(new),
        NewGuest::Vm(new) => New::Vm(new),
        NewGuest::Clone(new) => New::Clone(new),
    };
    // It goes on when the page closes, so an accepted job is never left without its task.
    let action = async move { jobs::create(&state, id, new, proof).await };
    accepted(tokio::spawn(action).await)
}

pub async fn official(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Official>>, ApiError> {
    let (client, node) = online(&state, id).await?;
    let templates = client.official_templates(&node.pve_node).await;
    Ok(Json(templates.map_err(refusal)?))
}

#[derive(Deserialize)]
pub struct Download {
    storage: String,
    name: String,
}

pub async fn download(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Body(Download { storage, name }): Body<Download>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let (client, node) = online(&state, id).await?;
    let task = client.download_template(&node.pve_node, &storage, &name);
    let upid = task.await.map_err(refusal)?;
    tracing::info!("template {name}: download requested");
    Ok((StatusCode::ACCEPTED, Json(json!({ "upid": upid }))))
}

#[derive(Deserialize)]
pub struct TaskQuery {
    upid: String,
}

#[derive(Serialize)]
pub struct TaskAnswer {
    outcome: Outcome,
    /// What Proxmox wrote.
    message: String,
}

pub async fn task_state(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    query: Result<Query<TaskQuery>, QueryRejection>,
) -> Result<Json<TaskAnswer>, ApiError> {
    let TaskQuery { upid } = query.map_err(invalid)?.0;
    let (client, node) = online(&state, id).await?;
    let found = client.task_state(&node.pve_node, &upid).await;
    let (outcome, message) = match found.map_err(refusal)? {
        TaskState::Running => (Outcome::Running, String::new()),
        TaskState::Ended { outcome, message } => (outcome, message),
    };
    Ok(Json(TaskAnswer { outcome, message }))
}
