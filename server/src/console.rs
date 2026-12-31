//! Carries a console between a browser and its node.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{MissedTickBehavior, interval_at, timeout};
use tokio_tungstenite::tungstenite::Message as NodeMessage;

use crate::AppState;
use crate::api::ApiError;
use crate::auth;
use crate::pve::{Console, FRAME, NodeSocket, Screen};

/// How many can be open at the same time.
const MAX: usize = 8;
/// How many checks a browser can be silent for: a lost one would keep its place.
const SILENT_CHECKS: u32 = 3;
const CLOSING: Duration = Duration::from_secs(2);

/// The places for the consoles.
#[derive(Clone)]
pub struct Consoles(Arc<Semaphore>);

impl Default for Consoles {
    fn default() -> Consoles {
        Consoles(Arc::new(Semaphore::new(MAX)))
    }
}

impl Consoles {
    pub fn is_full(&self) -> bool {
        self.0.available_permits() == 0
    }

    /// The place is free again when the result is dropped.
    pub fn enter(&self) -> Option<OwnedSemaphorePermit> {
        self.0.clone().try_acquire_owned().ok()
    }
}

/// Runs until one side ends, or the session does. Then it closes both.
pub async fn relay(state: AppState, session: Vec<u8>, console: Console, browser: WebSocket) {
    let Console {
        screen,
        password,
        first,
        socket: node,
    } = console;
    let hello = match screen {
        Screen::Terminal => json!({ "screen": "terminal" }),
        Screen::Vnc => json!({ "screen": "vnc", "password": password }),
    };
    let (mut to_browser, mut from_browser) = browser.split();
    let (mut to_node, mut from_node) = node.split();
    let heard = AtomicBool::new(true);
    let open = async {
        to_browser.send(text(&hello)).await.ok()?;
        if !first.is_empty() {
            to_browser.send(Message::Binary(first)).await.ok()?;
        }
        let every = state.config.timing.keep_alive;
        show(&mut from_node, &mut to_browser, every).await
    };
    let reason = tokio::select! {
        _ = open => "ended",
        _ = type_in(&mut from_browser, &mut to_node, &heard) => "ended",
        reason = watch(&state, session, &heard) => reason,
    };
    let node_side = async {
        let _ = to_node.send(NodeMessage::Close(None)).await;
        let _ = to_node.close().await;
    };
    let browser_side = async {
        let _ = to_browser.send(Message::Close(frame(reason))).await;
        // Its answer comes after what it sent before. Closing earlier could lose the reason.
        while let Some(Ok(_)) = from_browser.next().await {}
    };
    let _ = timeout(CLOSING, async { tokio::join!(node_side, browser_side) }).await;
}

/// Tells the browser why there is no console.
pub async fn refuse(mut browser: WebSocket, error: ApiError) {
    let error = json!({ "error": { "code": error.code, "message": error.message } });
    let closing = async {
        let _ = browser.send(text(&error)).await;
        let _ = browser.send(Message::Close(frame("ended"))).await;
        while let Some(Ok(_)) = browser.recv().await {}
    };
    let _ = timeout(CLOSING, closing).await;
}

/// Each message waits for the one before: a slow browser slows the node.
async fn show(
    node: &mut SplitStream<NodeSocket>,
    browser: &mut SplitSink<WebSocket, Message>,
    every: Duration,
) -> Option<()> {
    let mut pings = interval_at(tokio::time::Instant::now() + every, every);
    pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let message = tokio::select! {
            message = node.next() => match message?.ok()? {
                message @ (NodeMessage::Binary(_) | NodeMessage::Text(_)) => {
                    Message::Binary(message.into_data())
                }
                NodeMessage::Close(_) => return None,
                _ => continue,
            },
            _ = pings.tick() => Message::Ping(Vec::new().into()),
        };
        browser.send(message).await.ok()?;
    }
}

async fn type_in(
    browser: &mut SplitStream<WebSocket>,
    node: &mut SplitSink<NodeSocket, NodeMessage>,
    heard: &AtomicBool,
) -> Option<()> {
    loop {
        let message = browser.next().await?.ok()?;
        heard.store(true, Ordering::Relaxed);
        let mut data = match message {
            message @ (Message::Binary(_) | Message::Text(_)) => message.into_data(),
            Message::Close(_) => return None,
            _ => continue,
        };
        while !data.is_empty() {
            let part = data.split_to(data.len().min(FRAME));
            node.send(NodeMessage::Binary(part)).await.ok()?;
        }
    }
}

/// Ends when the session does, or when the browser is lost.
pub async fn watch(state: &AppState, session: Vec<u8>, heard: &AtomicBool) -> &'static str {
    let mut silent = 0;
    loop {
        tokio::time::sleep(state.config.timing.keep_alive).await;
        let now = state.clock.now();
        if !matches!(
            auth::is_open(&state.db, session.clone(), now).await,
            Ok(true)
        ) {
            return "login_required";
        }
        silent = if heard.swap(false, Ordering::Relaxed) {
            0
        } else {
            silent + 1
        };
        if silent == SILENT_CHECKS {
            return "ended";
        }
    }
}

pub fn text(data: &serde_json::Value) -> Message {
    Message::Text(data.to_string().into())
}

pub fn frame(reason: &'static str) -> Option<CloseFrame> {
    Some(CloseFrame {
        code: axum::extract::ws::close_code::NORMAL,
        reason: reason.into(),
    })
}
