//! The API for other programs. It has two formats: the one of Proxmox VE, as one cluster made of
//! all the nodes, and the one of Proxmox Datacenter Manager, as one remote for each node.
//!
//! A request goes through these steps: the token, the call, the node and the guest that
//! the address names, the permission, the parameters, and at last the node itself.

mod answer;
mod core;
mod pdm;
mod privileges;
mod pve;
mod record;
mod tokens;

pub use core::calls::{CALLS, Call, Need, ONE_NODE};
pub use pdm::{ROUTES, Route};
pub use privileges::Privilege;
pub use record::{Entry, Record};
pub use tokens::{Grant, Place, Target, Token, TokenError, Tokens, is_token_name};

use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{Method, header};
use axum::response::Response;
use serde_json::{Map as Object, Value, json};
use tokio::sync::Semaphore;

pub(crate) use tokens::unescape;

use crate::AppState;
use crate::nodes::Node;
use answer::{Answer, Format};
use core::Fault;
use core::calls::Places;

const BASE: &str = "/api2";
/// Of what the record keeps of a request.
const LONGEST_NAME: usize = 64;
/// Of the text of an error, in the record.
const LONGEST_MESSAGE: usize = 500;
const MOST_NAMES: usize = 40;
const LONGEST_BODY: usize = 64 * 1024;
const CONFLICT: &str = "duplicate parameter (already defined in URI) with conflicting values!";
/// Wrong tokens that wait at the same time. The ones after these get their answer at once.
static WAITING: Semaphore = Semaphore::const_new(100);

type Params = Vec<(String, String)>;

/// What an address names, for the record.
struct Named {
    method: Method,
    /// The address of the call of the core, so it has one name in both formats.
    call: &'static str,
    /// As the client wrote it, whether it exists or not.
    name: String,
    node: Option<Node>,
    vmid: Option<u32>,
}

/// A served call of one of the formats.
enum Found {
    Pve(pve::Found),
    Pdm(pdm::Found),
}

impl Found {
    fn places(&self) -> &Places<'static> {
        match self {
            Found::Pve(found) => found.places(),
            Found::Pdm(found) => found.places(),
        }
    }

    fn named(&self) -> Named {
        match self {
            Found::Pve(found) => found.named(),
            Found::Pdm(found) => found.named(),
        }
    }

    async fn answer(
        &self,
        state: &AppState,
        token: Token,
        params: Result<Params, Fault>,
    ) -> Answer {
        match self {
            Found::Pve(found) => found.answer(state, token, params).await,
            Found::Pdm(found) => found.answer(state, token, params).await,
        }
    }
}

impl Format {
    fn of(parts: &Parts) -> Format {
        if authorization(parts).trim().starts_with("PDMAPIToken") {
            Format::Pdm
        } else {
            Format::Pve
        }
    }

    fn internal(self, error: &anyhow::Error) -> Answer {
        match self {
            Format::Pve => pve::internal(error),
            Format::Pdm => pdm::internal(error),
        }
    }
}

/// Answers every request under `/api2`.
pub async fn serve(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let format = Format::of(&parts);
    answer(&state, parts, body, format).await
}

/// The same on the port of Proxmox VE, which knows only its own format.
pub async fn serve_pve(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    answer(&state, parts, body, Format::Pve).await
}

async fn answer(state: &AppState, parts: Parts, body: Body, format: Format) -> Response {
    match respond(state, parts, body, format).await {
        Ok(answer) | Err(answer) => answer.into_response(format),
    }
}

async fn respond(
    state: &AppState,
    parts: Parts,
    body: Body,
    format: Format,
) -> Result<Answer, Answer> {
    let full = parts.uri.path();
    let path = full.strip_prefix(BASE);
    // Proxmox has other formats too, for its own pages.
    let path = path
        .and_then(|path| path.strip_prefix("/json"))
        .filter(|path| path.is_empty() || path.starts_with('/'));
    if path.is_none() && format == Format::Pve {
        return Err(Answer::bare(501, "no such uri"));
    }
    let token = enter(state, &parts, format).await?;

    let nodes = state.nodes.list().await;
    let nodes = nodes.map_err(|error| format.internal(&error))?;
    let names = path.and_then(split);
    let found = match format {
        Format::Pve => {
            let found = names.and_then(|names| pve::Found::new(nodes, &parts.method, &names));
            let shown = path.and_then(tokens::unescape);
            let shown = shown.unwrap_or_else(|| path.unwrap_or_default().to_owned());
            let shown = if shown.is_empty() { "/" } else { &shown };
            let found = found.map(Found::Pve);
            found.ok_or_else(|| pve::no_call(&parts.method, shown))?
        }
        Format::Pdm => {
            let names = names.as_deref();
            let found = names.and_then(|names| pdm::Found::new(nodes, &parts.method, names));
            let found = found.map(Found::Pdm);
            found.ok_or_else(|| pdm::no_call(&parts.method, full, names))?
        }
    };
    let body = to_bytes(body, LONGEST_BODY).await;
    let body = body.map_err(|_| match format {
        Format::Pve => Answer::bare(413, "Request Entity Too Large"),
        Format::Pdm => Answer::plain(413, "Request Entity Too Large"),
    })?;
    let params = read_params(&parts, &body, found.places());
    if parts.method == Method::GET {
        return Ok(found.answer(state, token, params).await);
    }
    // It goes on when the client closes, so every change has its trace.
    let state = state.clone();
    let change = tokio::spawn(async move {
        let mut entry = trace(&state, &token, &found.named(), params.as_ref().ok());
        let answer = found.answer(&state, token, params).await;
        entry.status = answer.recorded;
        let message = answer.note.as_deref().unwrap_or(answer.message());
        entry.message = message.chars().take(LONGEST_MESSAGE).collect();
        entry.upid.clone_from(&answer.upid);
        tracing::info!(
            "API token {}: {} {}: {}",
            entry.token,
            entry.method,
            entry.call,
            entry.status
        );
        if let Err(error) = state.record.add(entry).await {
            tracing::error!("cannot record an action of the API: {error:#}");
        }
        answer
    });
    change.await.map_err(|error| format.internal(&error.into()))
}

/// What is known of a change before it happens.
fn trace(state: &AppState, token: &Token, named: &Named, params: Option<&Params>) -> Entry {
    let guest = named.node.as_ref().zip(named.vmid);
    let guest = guest.and_then(|(node, vmid)| state.guests.get(node.id, vmid).ok());
    let mut options: Vec<_> = params
        .into_iter()
        .flatten()
        .map(|(name, _)| name.chars().take(LONGEST_NAME).collect())
        .take(MOST_NAMES)
        .collect();
    options.dedup();
    Entry {
        time: state.clock.now(),
        token_id: token.id,
        token: token.name.clone(),
        method: named.method.to_string(),
        call: named.call.to_owned(),
        node: named.name.chars().take(LONGEST_NAME).collect(),
        node_id: named.node.as_ref().map(|node| node.id),
        vmid: named.vmid,
        guest: guest.map(|guest| guest.status.name).unwrap_or_default(),
        options,
        status: 0,
        message: String::new(),
        upid: None,
    }
}

fn authorization(parts: &Parts) -> &str {
    let header = parts.headers.get(header::AUTHORIZATION);
    header
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

/// The token of the request. Without a good one, the answer comes late.
async fn enter(state: &AppState, parts: &Parts, format: Format) -> Result<Token, Answer> {
    let header = authorization(parts);
    // The port of Proxmox VE does not take the word of the other.
    if Format::of(parts) == format
        && let Some(token) = state.tokens.check(header, state.clock.now()).await
    {
        return Ok(token);
    }
    if let Ok(_waiting) = WAITING.try_acquire() {
        tokio::time::sleep(state.config.timing.wrong_token).await;
    }
    if format == Format::Pdm {
        return Err(Answer::plain(401, "authentication failed"));
    }
    let text = if header.contains("PVEAPIToken") {
        "invalid token value!"
    } else {
        "No ticket"
    };
    Err(Answer::bare(401, text))
}

/// The parts of an address. There are none if one of them could mean something else later.
fn split(path: &str) -> Option<Vec<String>> {
    let path = path.trim_matches('/');
    if path.is_empty() {
        return Some(Vec::new());
    }
    path.split('/')
        .map(|part| {
            let part = tokens::unescape(part)?;
            let strange = |c: char| c == '/' || c == '\\' || c.is_control();
            let bad = part.is_empty() || part == "." || part == ".." || part.contains(strange);
            (!bad).then_some(part)
        })
        .collect()
}

/// The parameters of the body and of the address, without those that the address has already.
fn read_params(parts: &Parts, body: &[u8], places: &Places<'_>) -> Result<Params, Fault> {
    let bad = || Fault::Unreadable;
    let mut params = Params::new();
    let mut add = |new: Params| {
        // As in Proxmox, those of the address win.
        params.retain(|(name, _)| !new.iter().any(|(other, _)| other == name));
        params.extend(new);
    };
    if parts.method == Method::POST || parts.method == Method::PUT {
        let kind = parts.headers.get(header::CONTENT_TYPE);
        let kind = kind
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or_default().trim();
        if kind.eq_ignore_ascii_case("application/json") && !body.is_empty() {
            add(from_json(body).ok_or_else(bad)?);
        } else {
            let text = std::str::from_utf8(body).map_err(|_| bad())?;
            add(from_form(text).ok_or_else(bad)?);
        }
    }
    add(from_form(parts.uri.query().unwrap_or_default()).ok_or_else(bad)?);
    let mut errors = Object::new();
    params.retain(|(name, value)| {
        let Some((_, place)) = places.iter().find(|(place, _)| place == name) else {
            return true;
        };
        if place != value {
            errors.insert(name.clone(), json!(CONFLICT));
        }
        false
    });
    if errors.is_empty() {
        Ok(params)
    } else {
        Err(Fault::Wrong(errors))
    }
}

fn from_form(text: &str) -> Option<Params> {
    let pairs = text.split(['&', ';']).filter(|pair| !pair.is_empty());
    pairs
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let read = |text: &str| tokens::unescape(&text.replace('+', " "));
            Some((read(name)?, read(value)?))
        })
        .collect()
}

fn from_json(body: &[u8]) -> Option<Params> {
    let object: Object<String, Value> = serde_json::from_slice(body).ok()?;
    let mut params = Params::new();
    for (name, value) in object {
        let values = match value {
            Value::Array(values) => values,
            Value::Null => continue,
            value => vec![value],
        };
        for value in values {
            let text = match value {
                Value::String(text) => text,
                Value::Bool(yes) => u8::from(yes).to_string(),
                Value::Number(number) => number.to_string(),
                _ => return None,
            };
            params.push((name.clone(), text));
        }
    }
    Some(params)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_split() {
        let parts = |path| split(path).map(|parts| parts.join("|"));
        assert_eq!(
            parts("/nodes/node-a/lxc").as_deref(),
            Some("nodes|node-a|lxc")
        );
        assert_eq!(parts("/nodes/").as_deref(), Some("nodes"));
        assert_eq!(
            parts("/tasks/UPID%3Aa%40pve").as_deref(),
            Some("tasks|UPID:a@pve")
        );
        for bad in [
            "/a/../b",
            "/a/%2e%2e/b",
            "/a%2Fb",
            "/a//b",
            "/a/%5C",
            "/a/%0a",
            "/a/%zz",
            "/a/%2",
        ] {
            assert_eq!(parts(bad), None, "{bad}");
        }
    }

    #[test]
    fn bodies_are_read() {
        let form = from_form("a=1+2&b=%26%3D&c&d=x;e=y").unwrap();
        let form: Vec<_> = form.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(
            form,
            [("a", "1 2"), ("b", "&="), ("c", ""), ("d", "x"), ("e", "y")]
        );
        let json = from_json(br#"{"a":true,"b":5,"c":["x","y"],"d":null}"#).unwrap();
        let json: Vec<_> = json.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(json, [("a", "1"), ("b", "5"), ("c", "x"), ("c", "y")]);
        assert_eq!(from_json(b"[1]"), None);
        assert_eq!(from_json(br#"{"a":{"b":1}}"#), None);
    }
}
