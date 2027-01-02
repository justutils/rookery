//! Why a request got no good answer. Each format has its own words for it.

use serde_json::{Map as Object, Value, json};

use super::super::Privilege;
use crate::jobs::Action;
use crate::pve::GuestId;

#[derive(Debug)]
pub enum Fault {
    /// The body or the address cannot be read.
    Unreadable,
    /// No permission there. One of the privileges is enough.
    Forbidden {
        place: Where,
        privileges: Vec<Privilege>,
    },
    /// The parameters that the call refuses, with the reasons.
    Wrong(Object<String, Value>),
    NoNode,
    NoGuest,
    /// Rookery knows that the node does not answer.
    Off,
    /// The connection did not open or broke. After 596 the node may have done it.
    Lost {
        status: u16,
        message: String,
    },
    /// What the node answered, with its own names and IDs.
    Node {
        status: u16,
        message: String,
        errors: Option<Object<String, Value>>,
    },
    /// The node refuses the token of Rookery. The one of the client is good.
    NodeToken,
    /// Another action holds the guest.
    Locked {
        guest: GuestId,
        running: Action,
    },
    /// The node is already shutting down.
    Busy,
    /// The node is installing updates.
    Updating,
    /// One of its guests is installing updates.
    GuestUpdating,
    Internal(anyhow::Error),
}

/// What the missing permission is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Everywhere,
    Node,
    Guest,
}

impl Fault {
    pub fn wrong(name: &str, text: &str) -> Fault {
        Fault::Wrong(Object::from_iter([(name.to_owned(), json!(text))]))
    }

    pub fn node(status: u16, message: &str) -> Fault {
        Fault::Node {
            status,
            message: message.to_owned(),
            errors: None,
        }
    }

    pub fn lost(status: u16, message: &str) -> Fault {
        Fault::Lost {
            status,
            message: message.to_owned(),
        }
    }
}

impl From<anyhow::Error> for Fault {
    fn from(error: anyhow::Error) -> Fault {
        Fault::Internal(error)
    }
}
