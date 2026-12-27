//! Live updates for the open pages.

use std::convert::Infallible;

use axum::extract::State;
use axum::response::sse::{Event, Sse};
use futures_util::stream::{self, Stream};

use super::Admin;
use crate::AppState;
use crate::auth;

/// Sends the whole list of nodes at once, and again at every change.
pub async fn events(
    Admin(session): Admin,
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut changes = state.poller.subscribe();
    changes.mark_changed();
    let start = (state, changes, session.token_hash);
    Sse::new(stream::unfold(
        start,
        |(state, mut changes, token)| async move {
            let event = tokio::select! {
                result = changes.changed() => {
                    result.ok()?;
                    let nodes = state.poller.snapshot();
                    Event::default().event("nodes").json_data(nodes).ok()?
                }
                () = tokio::time::sleep(state.config.timing.keep_alive) => {
                    // A logout in another page must also end this one.
                    let now = state.clock.now();
                    if !auth::is_open(&state.db, token.clone(), now).await.ok()? {
                        return None;
                    }
                    // The page notices a dead connection when these stop. It cannot see comments.
                    Event::default().event("ping").data("{}")
                }
            };
            Some((Ok(event), (state, changes, token)))
        },
    ))
}
