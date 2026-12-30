//! From the results of the core to the answers of PDM.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::super::answer::Answer;
use super::super::core::{Ask, Fault};
use super::Found;
use super::routes::Shape;
use super::types;

/// What Rookery says of itself. It follows this version of PDM.
pub fn own(shape: Shape) -> Value {
    match shape {
        Shape::Ping => json!("pong"),
        Shape::Version => json!({ "version": "1.2", "release": "2", "repoid": "rookery" }),
        _ => Value::Null,
    }
}

impl Found {
    pub(super) async fn show(
        &self,
        ask: &Ask<'_>,
        _ours: &HashMap<String, String>,
    ) -> Result<Answer, Fault> {
        match self.route.shape {
            Shape::Ping | Shape::Version => Ok(Answer::data(own(self.route.shape))),
            Shape::Same => Ok(self.cast(ask.one().await?)),
        }
    }

    /// The whole body of a node, with the types of the description.
    fn cast(&self, mut body: Value) -> Answer {
        match types::cast(&mut body["data"], &self.described.returns) {
            Ok(()) => Answer::body(body),
            Err(text) => Answer::plain(400, &text),
        }
    }
}
