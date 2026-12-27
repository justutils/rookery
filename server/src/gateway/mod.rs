//! The API that looks like the one of a Proxmox VE cluster made of all the nodes.

pub mod ids;
mod privileges;
mod tokens;

pub use privileges::Privilege;
pub use tokens::{Grant, Place, Target, Token, TokenError, Tokens, is_token_name};
