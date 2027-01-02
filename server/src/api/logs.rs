//! The whole log and the whole task list of a node.

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};

use super::reads::{invalid, online, refusal};
use super::{Admin, ApiError};
use crate::AppState;
use crate::pve::{LOG_LEVELS, Level, LogPage, LogQuery, Task, TaskState, Version, shorten};
use crate::tasks::{self, TaskFilter, When};

const TASKS: u32 = 50;
const LINES: u32 = 500;
const LONGEST_RANGE: i64 = 7 * 24 * 3600;

#[derive(Deserialize)]
pub struct TaskQuery {
    vmid: Option<u32>,
    #[serde(default)]
    start: u32,
}

/// From the newest.
pub async fn tasks(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    query: Result<Query<TaskQuery>, QueryRejection>,
) -> Result<Json<Vec<Task>>, ApiError> {
    let TaskQuery { vmid, start } = query.map_err(invalid)?.0;
    let (client, node) = online(&state, id).await?;
    let tasks = client.task_list(&node.pve_node, vmid, start, TASKS).await;
    Ok(Json(tasks.map_err(refusal)?))
}

#[derive(Deserialize)]
pub struct ManyQuery {
    node: Option<i64>,
    group: Option<String>,
    vmid: Option<u32>,
    #[serde(default)]
    errors: bool,
    #[serde(default)]
    running: bool,
    #[serde(default)]
    start: usize,
}

#[derive(Serialize)]
pub struct NodeTask {
    node_id: i64,
    #[serde(flatten)]
    task: Task,
}

#[derive(Serialize)]
pub struct Tasks {
    tasks: Vec<NodeTask>,
    /// The nodes that did not answer.
    missing: Vec<i64>,
    /// There are older ones.
    more: bool,
}

/// The tasks of one node, of a group or of all of them, from the newest.
pub async fn all_tasks(
    _: Admin,
    State(state): State<AppState>,
    query: Result<Query<ManyQuery>, QueryRejection>,
) -> Result<Json<Tasks>, ApiError> {
    let query = query.map_err(invalid)?.0;
    let filter = TaskFilter {
        vmid: query.vmid,
        errors: query.errors,
        running: query.running,
        ..TaskFilter::default()
    };
    let limit = TASKS as usize;
    let deepest = query.node.map_or(tasks::DEEPEST, |_| tasks::MOST);
    let end = query.start.saturating_add(limit);
    if end > deepest {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "deep_page",
            "Choose one node to see older tasks",
        ));
    }
    let read = async |id: i64| -> Result<Vec<Task>, ApiError> {
        let (client, node) = online(&state, id).await?;
        // One more says whether there are older ones.
        let tasks = client.tasks_with(&node.pve_node, &filter, end + 1).await;
        tasks.map_err(refusal)
    };
    let mut missing = Vec::new();
    let mut lists = Vec::new();
    if let Some(id) = query.node {
        lists.push((id, read(id).await?));
    } else {
        let nodes = state.nodes.list().await?.into_iter();
        let nodes = nodes.filter(|node| query.group.is_none() || node.group == query.group);
        let asked = nodes.map(async |node| {
            let tasks = tokio::time::timeout(tasks::PATIENCE, read(node.id)).await;
            (node.id, tasks.ok().and_then(Result::ok))
        });
        for (id, tasks) in join_all(asked).await {
            match tasks {
                Some(tasks) => lists.push((id, tasks)),
                None => missing.push(id),
            }
        }
    }
    let when = |task: &Task| When {
        started: task.started,
        ended: task.ended,
    };
    let mut page = tasks::join(lists, when, query.start, limit + 1);
    let more = page.len() > limit;
    page.truncate(limit);
    let page = page.into_iter();
    Ok(Json(Tasks {
        tasks: page
            .map(|(node_id, task)| NodeTask { node_id, task })
            .collect(),
        missing,
        more,
    }))
}

#[derive(Deserialize)]
pub struct TextQuery {
    upid: String,
    #[serde(default)]
    start: u32,
}

#[derive(Serialize)]
pub struct TaskText {
    lines: Vec<String>,
    /// More can come.
    running: bool,
}

pub async fn task_text(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    query: Result<Query<TextQuery>, QueryRejection>,
) -> Result<Json<TaskText>, ApiError> {
    let TextQuery { upid, start } = query.map_err(invalid)?.0;
    let (client, node) = online(&state, id).await?;
    let node = &node.pve_node;
    if !upid.starts_with(&format!("UPID:{node}:")) {
        return Err(wrong("task_not_found", "This task is not of this server"));
    }
    // The state first: what a task writes at its end is then in the text.
    let running = client.task_state(node, &upid).await.map_err(refusal)?;
    let lines = client.task_log(node, &upid, start, LINES).await;
    Ok(Json(TaskText {
        lines: lines.map_err(refusal)?,
        running: matches!(running, TaskState::Running),
    }))
}

#[derive(Deserialize)]
pub struct JournalQuery {
    level: Option<Level>,
    service: Option<String>,
    since: Option<i64>,
    until: Option<i64>,
    before: Option<String>,
}

pub async fn journal(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    query: Result<Query<JournalQuery>, QueryRejection>,
) -> Result<Json<LogPage>, ApiError> {
    let query = query.map_err(invalid)?.0;
    let range = match (query.since, query.until) {
        (None, None) => None,
        (Some(from), Some(to)) if from >= 0 && from <= to && to - from <= LONGEST_RANGE => {
            Some((from, to))
        }
        _ => return Err(wrong("log_range", "A range can have up to 7 days")),
    };
    let service = query.service.filter(|service| !service.is_empty());
    if service.as_ref().is_some_and(|service| !is_service(service)) {
        return Err(wrong("log_service", "This service name is not valid"));
    }
    let is_place = |c: char| c.is_ascii_alphanumeric() || "=;_-".contains(c);
    let before = query.before;
    if before
        .as_ref()
        .is_some_and(|text| text.len() > 400 || !text.chars().all(is_place))
    {
        return Err(wrong("invalid_request", "The request is not valid"));
    }
    let (client, node) = online(&state, id).await?;
    let version = Version {
        version: node.version.unwrap_or_default(),
    };
    let levels = version.is_at_least(LOG_LEVELS);
    if service.is_some() && !levels {
        let text = "This server cannot filter by service before Proxmox VE 9.2.4";
        return Err(wrong("log_no_service", text));
    }
    let query = LogQuery {
        level: query.level,
        service,
        range,
        before,
    };
    let page = client.log_page(&node.pve_node, &query, levels, LINES).await;
    let mut page = page.map_err(refusal)?;
    for entry in &mut page.entries {
        shorten(&mut entry.message);
    }
    Ok(Json(page))
}

/// The characters that Proxmox accepts. Some of them are wildcards.
fn is_service(service: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || "_.@:*?![]/-".contains(c);
    service.len() <= 128 && service.chars().all(known)
}

fn wrong(code: &'static str, text: &str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, text)
}
