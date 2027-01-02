//! The format of Proxmox Datacenter Manager: each node is a remote of its own, and the guests
//! keep their ID.

mod routes;
mod search;
mod shapes;
mod top;
mod types;

pub use routes::{ROUTES, Route};

use std::collections::HashMap;

use axum::http::Method;
use serde_json::{Map as Object, Value, json};

use super::answer::Answer;
use super::core::calls::{self, CALLS, Call, ONE_NODE, Places};
use super::core::{Ask, Asked, Fault, Where};
use super::pve::ids::Map;
use super::pve::locked;
use super::{Named, Params, Token};
use crate::AppState;
use crate::nodes::Node;
use crate::pve::NOT_CONNECTED;
use routes::Shape;
use types::Described;

/// Some parameters are lists here, and one text in Proxmox VE.
const LISTS: &[(&str, &str)] = &[
    ("content", ","),
    ("delete", ","),
    ("revert", ","),
    ("tags", ";"),
];
/// What a parameter is for PDM alone.
const OURS: &[&str] = &[
    "folder",
    "kind",
    "max-age",
    "resource-type",
    "search",
    "wait",
];

/// A served call, with what its address names.
pub struct Found {
    route: &'static Route,
    described: &'static Described,
    call: Option<&'static Call>,
    places: Places<'static>,
    nodes: Vec<Node>,
    node: Option<Node>,
    vmid: Option<u32>,
}

/// The parameters, once they are those of Proxmox VE.
struct Read {
    params: Params,
    ours: HashMap<String, String>,
    wrong: Object<String, Value>,
}

/// The names that PDM accepts for a remote. A node with another name is not in this format.
pub fn is_remote_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
    (2..=32).contains(&name.len())
        && name.starts_with(plain)
        && name.chars().all(|c| plain(c) || c == '.' || c == '-')
}

/// A group with another name is a folder that PDM cannot have, so its nodes have none.
fn folder_of(node: &Node) -> Option<&str> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let good = |name: &&str| {
        name.starts_with(plain) && name.chars().all(|c| plain(c) || c == '.' || c == '-')
    };
    node.group.as_deref().filter(good)
}

impl Found {
    pub fn new(nodes: Vec<Node>, method: &Method, parts: &[String]) -> Option<Found> {
        let served = ROUTES.iter().filter(|route| route.method == *method);
        let mut served = served.filter_map(|one| Some((one, calls::places(one.path, parts)?)));
        let (route, places) = served.next()?;
        let mut nodes: Vec<_> = Map::new(nodes).served().cloned().collect();
        nodes.retain(|node| is_remote_name(node.name_in_api()));
        let mut found = Found {
            described: types::described(method, route.path)?,
            call: route.call.and_then(|path| core_call(method, path)),
            route,
            places,
            nodes,
            node: None,
            vmid: None,
        };
        let mut nodes = found.nodes.iter();
        let node = nodes.find(|node| node.name_in_api() == found.remote());
        found.node = node.cloned();
        let vmid = found.place("vmid");
        let number = vmid.parse().ok().filter(|id| *id >= 100);
        found.vmid = number.filter(|id: &u32| id.to_string() == vmid);
        Some(found)
    }

    pub fn places(&self) -> &Places<'static> {
        &self.places
    }

    pub fn named(&self) -> Named {
        Named {
            method: self.route.method.clone(),
            call: self.call.map_or(self.route.path, |call| call.path),
            name: self.remote().to_owned(),
            node: self.node.clone(),
            vmid: self.vmid,
        }
    }

    fn place(&self, wanted: &str) -> &str {
        let found = self.places.iter().find(|(name, _)| *name == wanted);
        found.map(|(_, value)| value.as_str()).unwrap_or_default()
    }

    /// The remote that the address names. Empty for the calls about all of them.
    fn remote(&self) -> &str {
        match self.place("remote") {
            "" => self.place("id"),
            name => name,
        }
    }

    pub async fn answer(
        &self,
        state: &AppState,
        token: Token,
        params: Result<Params, Fault>,
    ) -> Answer {
        let answer = match params {
            Ok(params) => self.ask(state, token, params).await,
            Err(fault) => Err(fault),
        };
        answer.unwrap_or_else(|fault| self.fault(fault))
    }

    async fn ask(&self, state: &AppState, token: Token, params: Params) -> Result<Answer, Fault> {
        let mut read = self.read(params);
        let Some(call) = self.call else {
            if !read.wrong.is_empty() {
                return Err(Fault::Wrong(read.wrong));
            }
            return Ok(Answer::data(shapes::own(self.route.shape)));
        };
        if !self.remote().is_empty() {
            // First the permission, so that nobody learns which remotes there are.
            let node = self.node.as_ref().map(|node| node.id);
            if !token.reaches(node, &state.guests) {
                return Err(Fault::Forbidden {
                    place: Where::Node,
                    privileges: Vec::new(),
                });
            }
            if node.is_none() {
                return Err(Fault::NoNode);
            }
        }
        let upid = self.upid(&mut read.wrong);
        let snapshot = Some(self.place("snapname")).filter(|name| !name.is_empty());
        let asked = Asked {
            node: self.node.clone(),
            vmid: self.vmid,
            upid,
            snapshot: snapshot.map(str::to_owned),
            params: read.params,
            wrong: read.wrong,
        };
        let ask = Ask::new(state, token, call, asked)?;
        self.show(&ask, &read.ours).await
    }

    /// Checks the parameters, and gives them the form of Proxmox VE.
    fn read(&self, params: Params) -> Read {
        let mut read = Read {
            params: Params::new(),
            ours: HashMap::new(),
            wrong: Object::new(),
        };
        let mut seen: Vec<String> = Vec::new();
        for (name, value) in params {
            let field = self.described.param(&name);
            let known = self.route.params.contains(&name.as_str());
            let Some(field) = field.filter(|_| known) else {
                let text = "schema does not allow additional properties";
                read.wrong.insert(name, json!(text));
                continue;
            };
            let value = match types::param(&value, &field.kind) {
                Ok(value) => value,
                Err(text) => {
                    read.wrong.insert(name, json!(text));
                    continue;
                }
            };
            seen.push(name.clone());
            let name = name.as_str();
            let list = LISTS.iter().find(|(list, _)| *list == name);
            if matches!(self.route.shape, Shape::AllTasks | Shape::Top) {
                // These can be there more than once.
                let list = ["statusfilter", "leaderboard-type"].contains(&name);
                let old = read.ours.remove(name).filter(|_| list);
                let value = old.map_or(value.clone(), |old| format!("{old},{value}"));
                read.ours.insert(name.to_owned(), value);
            } else if name == "node" {
                self.check_node(&value, &mut read.wrong);
            } else if name == "state" {
                match value.as_str() {
                    // The one of Proxmox VE, if nothing is asked.
                    "pending" => {}
                    "active" => read.params.push(("current".to_owned(), "1".to_owned())),
                    _ => {
                        let text = "value is not defined in the enumeration.";
                        read.wrong.insert(name.to_owned(), json!(text));
                    }
                }
            } else if OURS.contains(&name) {
                read.ours.insert(name.to_owned(), value);
            } else if let Some((_, separator)) = list
                && let Some((_, text)) = read.params.iter_mut().find(|(one, _)| one == name)
            {
                text.push_str(separator);
                text.push_str(&value);
            } else {
                read.params.push((name.to_owned(), value));
            }
        }
        for field in &self.described.params {
            let given = self.places.iter().any(|(name, _)| *name == field.name);
            let given = given || seen.contains(&field.name) || read.wrong.contains_key(&field.name);
            // PDM has a default for this one, although its description does not say so.
            if !field.optional && !given && field.name != "state" {
                let text = "property is missing and it is not optional";
                read.wrong.insert(field.name.clone(), json!(text));
            }
        }
        if self.places.iter().any(|(name, _)| *name == "node") {
            self.check_node(self.place("node"), &mut read.wrong);
        }
        if !self.place("vmid").is_empty() && self.vmid.is_none() {
            let text = "Expected an integer of at least 100.";
            read.wrong.insert("vmid".to_owned(), json!(text));
        }
        read
    }

    /// A remote has only one node.
    fn check_node(&self, name: &str, wrong: &mut Object<String, Value>) {
        if let Some(node) = &self.node
            && node.pve_node != name
        {
            let text = format!("this remote has no node '{name}'");
            wrong.insert("node".to_owned(), json!(text));
        }
    }

    /// The ID of a task as the node knows it. It must be of the remote in the address.
    fn upid(&self, wrong: &mut Object<String, Value>) -> Option<String> {
        let text = self.place("upid");
        let node = self.node.as_ref()?;
        if text.is_empty() {
            return None;
        }
        let of_node = |upid: &&str| {
            let parts: Vec<_> = upid.split(':').collect();
            parts.len() == 9 && parts[0] == "UPID" && parts[1] == node.pve_node
        };
        let upid = text
            .split_once('!')
            // Before the names had a type, PDM wrote them without.
            .filter(|(name, _)| name.strip_prefix("pve:").unwrap_or(name) == self.remote());
        let upid = upid.map(|(_, upid)| upid).filter(of_node);
        if upid.is_none() {
            let text = "this is not the ID of a task of this remote";
            wrong.insert("upid".to_owned(), json!(text));
        }
        upid.map(str::to_owned)
    }

    /// The words for what went wrong. Almost everything is a 400 in PDM.
    fn fault(&self, fault: Fault) -> Answer {
        let of_node =
            |status: u16, text: &str| format!("api error (status = {status}: {})", text.trim_end());
        let mut recorded = 400;
        let mut note = None;
        let text = match fault {
            Fault::Unreadable => "cannot read the parameters".to_owned(),
            Fault::Forbidden { .. } => return Answer::plain(403, "permission check failed"),
            Fault::NoNode => {
                return Answer::plain(404, &format!("no such remote '{}'", self.remote()));
            }
            Fault::NoGuest => return Answer::plain(404, "no such vmid"),
            Fault::Wrong(errors) => {
                let names: Vec<_> = errors.keys().map(|name| format!("'{name}'")).collect();
                let names = names.join(", ");
                note = Some(format!("parameter verification failed: {names}"));
                let mut errors = errors.iter().map(|(name, text)| {
                    let text = text.as_str().unwrap_or_default();
                    format!("'{name}': {text}")
                });
                let first = errors.next().unwrap_or_default();
                let rest: Vec<_> = errors.collect();
                if rest.is_empty() {
                    format!("parameter verification failed - {first}")
                } else {
                    let rest = rest.join("\n- ");
                    format!("parameter verification failed:\n- {first}\n- {rest}")
                }
            }
            Fault::Off => "the node does not answer".to_owned(),
            Fault::Lost { status, message } => {
                recorded = status;
                let message = message.trim_end();
                if status == NOT_CONNECTED {
                    format!("connection failed: {message}")
                } else if self.route.method == Method::GET {
                    message.to_owned()
                } else {
                    format!("{message}: the node may have done it")
                }
            }
            Fault::Node {
                status,
                message,
                errors,
            } => {
                let mut message = message.trim_end().to_owned();
                note = Some(of_node(status, &message));
                for (name, text) in errors.into_iter().flatten() {
                    let text = text.as_str().unwrap_or_default().trim_end().to_owned();
                    message.push_str(&format!(" {name}: {text}"));
                }
                of_node(status, &message)
            }
            Fault::NodeToken => "the node does not accept the token of Rookery".to_owned(),
            Fault::Locked { guest, running } => {
                of_node(500, &locked(guest, running, &guest.vmid.to_string()))
            }
            Fault::Updating => "the node is installing updates".to_owned(),
            Fault::GuestUpdating => "a guest is installing updates".to_owned(),
            Fault::Busy => "the node is already shutting down".to_owned(),
            Fault::Internal(error) => return internal(&error),
        };
        let mut answer = Answer::plain(400, &text);
        answer.recorded = recorded;
        answer.note = note;
        answer
    }
}

/// The call of the core for a route. Those of one node come first.
fn core_call(method: &Method, path: &str) -> Option<&'static Call> {
    let mut all = ONE_NODE.iter().chain(CALLS);
    all.find(|call| call.method == *method && call.path == path)
}

/// `path` as the client wrote it, and its parts if it has some.
pub fn no_call(method: &Method, path: &str, parts: Option<&[String]>) -> Answer {
    if parts.is_some_and(|parts| types::exists(method, parts)) {
        return Answer::plain(501, "Rookery does not serve this call of PDM");
    }
    Answer::plain(404, &format!("Path '{path}' not found."))
}

pub fn internal(error: &anyhow::Error) -> Answer {
    tracing::error!("API: {error:#}");
    Answer::plain(400, "internal error")
}

#[cfg(test)]
mod tests {
    use super::is_remote_name;

    #[test]
    fn names_of_remotes() {
        for good in ["pve", "_a", "0.b-c", &"a".repeat(32)] {
            assert!(is_remote_name(good), "{good}");
        }
        for bad in ["", "a", "-ab", ".ab", "a b", "a!b", "aè", &"a".repeat(33)] {
            assert!(!is_remote_name(bad), "{bad}");
        }
    }
}
