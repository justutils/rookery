//! HTTP routes.

mod agent;
mod assets;
mod auth;
mod authority;
mod config;
mod console;
mod create;
mod dashboard;
mod error;
mod events;
mod guest_updates;
mod guests;
mod jobs;
mod logs;
mod nodes;
mod notes;
mod power;
mod reads;
mod snapshots;
mod tokens;
mod updates;
mod views;

use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{MethodRouter, any, delete, get, post, put};
use axum::{Json, Router};
use serde_json::{Value, json};

pub use auth::Admin;
pub use error::{ApiError, Body};

use crate::AppState;
use crate::gateway;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/session", get(auth::session))
        .route("/setup", post(auth::setup))
        .route("/login", post(auth::login))
        .route("/logout", post(auth::logout))
        .route("/events", get(events::events))
        .route("/updates", get(updates::list))
        .route("/guest-updates", get(guest_updates::list))
        .route("/dashboard", get(dashboard::get).put(dashboard::save))
        .route("/views", get(views::list).post(views::create))
        .route("/views/{id}", put(views::update).delete(views::remove))
        .route("/nodes", get(nodes::list).post(nodes::create))
        .route("/nodes/probe", post(nodes::probe))
        .route("/nodes/{id}", put(nodes::update).delete(nodes::remove))
        .route("/nodes/{id}/history", get(reads::history))
        .route("/nodes/{id}/tasks", get(reads::tasks))
        .route("/nodes/{id}/log", get(reads::log))
        .route("/nodes/{id}/create-options", get(create::options))
        .route("/nodes/{id}/guests", post(create::create))
        .route(
            "/nodes/{id}/official-templates",
            get(create::official).post(create::download),
        )
        .route("/nodes/{id}/task-state", get(create::task_state))
        .route(
            "/nodes/{id}/guests/{vmid}",
            get(guests::get).put(guests::choose).delete(guests::delete),
        )
        .route(
            "/nodes/{id}/guests/{vmid}/agent",
            post(agent::invite).delete(agent::remove),
        )
        .route("/nodes/{id}/guests/{vmid}/updates", get(guest_updates::get))
        .route(
            "/nodes/{id}/guests/{vmid}/updates/check",
            post(guest_updates::check),
        )
        .route(
            "/nodes/{id}/guests/{vmid}/updates/install",
            post(guest_updates::install),
        )
        .route("/nodes/{id}/many", post(jobs::many))
        .route("/nodes/{id}/guests/{vmid}/start", post(jobs::start))
        .route("/nodes/{id}/guests/{vmid}/shutdown", post(jobs::shutdown))
        .route("/nodes/{id}/guests/{vmid}/stop", post(jobs::stop))
        .route("/nodes/{id}/guests/{vmid}/reboot", post(jobs::reboot))
        .route("/nodes/{id}/guests/{vmid}/reset", post(jobs::reset))
        .route("/nodes/{id}/guests/{vmid}/pause", post(jobs::pause))
        .route("/nodes/{id}/guests/{vmid}/resume", post(jobs::resume))
        .route("/nodes/{id}/guests/{vmid}/hibernate", post(jobs::hibernate))
        .route(
            "/nodes/{id}/guests/{vmid}/snapshots",
            get(snapshots::list).post(snapshots::create),
        )
        .route(
            "/nodes/{id}/guests/{vmid}/snapshots/{name}",
            delete(snapshots::delete),
        )
        .route(
            "/nodes/{id}/guests/{vmid}/snapshots/{name}/rollback",
            post(snapshots::roll_back),
        )
        .route("/nodes/{id}/guests/{vmid}/console", get(console::open))
        .route("/nodes/{id}/guests/{vmid}/links", put(guests::set_links))
        .route(
            "/nodes/{id}/guests/{vmid}/links/suggest",
            post(guests::suggest_links),
        )
        .route(
            "/nodes/{id}/guests/{vmid}/config",
            get(config::get).put(config::save),
        )
        .route(
            "/nodes/{id}/guests/{vmid}/config/revert",
            post(config::revert),
        )
        .route("/nodes/{id}/guests/{vmid}/disks", post(config::add_disk))
        .route(
            "/nodes/{id}/guests/{vmid}/disks/{name}/grow",
            post(config::grow_disk),
        )
        .route(
            "/nodes/{id}/guests/{vmid}/networks/{name}",
            put(config::save_card),
        )
        .route(
            "/nodes/{id}/guests/{vmid}/devices",
            put(config::save_devices),
        )
        .route("/jobs/{id}", delete(jobs::dismiss))
        .route("/jobs/{id}/output", get(jobs::output))
        .route("/tasks", get(logs::all_tasks))
        .route(
            "/nodes/{id}/notes",
            // The longest notes, with every character written the long way.
            get(notes::read)
                .put(notes::save)
                .layer(DefaultBodyLimit::max(512 * 1024)),
        )
        .route("/nodes/{id}/task-list", get(logs::tasks))
        .route("/nodes/{id}/task-log", get(logs::task_text))
        .route("/nodes/{id}/journal", get(logs::journal))
        .route(
            "/settings/authority",
            get(authority::get)
                .put(authority::save)
                .delete(authority::remove),
        )
        .route("/settings", get(jobs::settings).put(jobs::save_settings))
        .route("/tokens", get(tokens::list).post(tokens::create))
        .route("/tokens/actions", get(tokens::actions))
        .route("/tokens/{id}", put(tokens::update).delete(tokens::revoke))
        .route("/nodes/{id}/updates/check", post(updates::check))
        .route("/nodes/{id}/updates/changes", get(updates::changes))
        .route("/nodes/{id}/upgrade", post(updates::upgrade))
        .route("/nodes/{id}/upgrade/terminal", get(updates::terminal))
        .route("/nodes/{id}/update-history", get(updates::history))
        .route(
            "/nodes/{id}/update-history/{start}/{index}/changes",
            get(updates::transaction_changes),
        )
        .route(
            "/nodes/{id}/update-history/{start}/{index}/log",
            get(updates::transaction_log),
        )
        .route("/nodes/{id}/start", post(power::start))
        .route("/nodes/{id}/shutdown", post(power::shutdown))
        .route("/nodes/{id}/shutdown-preview", get(power::preview))
        .route("/nodes/{id}/reboot", post(power::reboot))
        .route("/nodes/{id}/dismiss", post(power::dismiss))
        .fallback(unknown)
        .layer(DefaultBodyLimit::max(64 * 1024));
    let agent = Router::new()
        .route("/v1/join", post(agent::join))
        .route("/v1/ask", post(agent::ask))
        .route("/v1/report", post(agent::report))
        .route("/v1/progress/{number}", post(agent::progress))
        .route("/v1/result/{number}", post(agent::result))
        .route("/install", get(agent::script))
        .fallback(unknown)
        .layer(DefaultBodyLimit::max(512 * 1024));
    Router::new()
        .nest("/api", api)
        .nest("/agent", agent)
        .fallback(assets::serve)
        .layer(middleware::from_fn(security_headers))
        .merge(gateway())
        .with_state(state)
}

/// The API for other programs, without the headers of the pages.
fn gateway() -> Router<AppState> {
    under_api2(any(gateway::serve))
}

fn under_api2(served: MethodRouter<AppState>) -> Router<AppState> {
    Router::new()
        .route("/api2", served.clone())
        .route("/api2/{*path}", served.clone())
        .route("/api2/", served)
}

/// What answers on the port of the API.
pub fn gateway_alone(state: AppState) -> axum::routing::IntoMakeService<Router> {
    under_api2(any(gateway::serve_pve))
        .with_state(state)
        .into_make_service()
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

async fn unknown() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "No such address")
}

/// The terminal and the screen set their styles from code, and draw the pointer from data.
const CONSOLE_POLICY: &str =
    "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:";

async fn security_headers(request: Request, next: Next) -> Response {
    let policy = match request.uri().path() {
        "/console.html" => CONSOLE_POLICY,
        _ => "default-src 'self'",
    };
    let mut response = next.run(request).await;
    for (name, value) in [
        ("content-security-policy", policy),
        ("x-frame-options", "DENY"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ] {
        response.headers_mut().insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    response
}
