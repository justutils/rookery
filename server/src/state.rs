//! What the console says about a node. No I/O here.

use serde::{Deserialize, Serialize};

/// Whether being off is an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Always,
    OnDemand,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Always => "always",
            Mode::OnDemand => "on_demand",
        }
    }
}
