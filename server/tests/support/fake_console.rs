//! The consoles of the small server: a terminal that repeats what it gets, and a VNC screen.

use std::sync::{Arc, Mutex};

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, WebSocketUpgrade};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;

/// It has the characters that an address must escape.
pub const TICKET: &str = "PVEVNC:6B49D200::a+b/c==";
pub const VNC_PASSWORD: &str = "vncpass1";
pub const USER: &str = "user@pve!panel";
/// What the terminal shows first.
pub const PROMPT: &str = "\x1b[32mguest\x1b[0m$ ";

#[derive(Clone, Default)]
pub struct Consoles {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    frames: Mutex<Vec<Vec<u8>>>,
    /// How many are open.
    open: watch::Sender<usize>,
    /// How many times the node closed them all.
    closed: watch::Sender<usize>,
}

pub fn answers() -> [(&'static str, Value); 3] {
    let terminal = json!({ "user": USER, "ticket": TICKET, "port": 5900, "upid": "UPID:x" });
    let mut screen = terminal.clone();
    screen["password"] = json!(VNC_PASSWORD);
    screen["cert"] = json!("");
    [
        ("/nodes/node-a/lxc/102/termproxy", terminal.clone()),
        ("/nodes/node-a/qemu/101/termproxy", terminal),
        ("/nodes/node-a/qemu/101/vncproxy", screen),
    ]
}

#[derive(Deserialize)]
struct Address {
    port: u16,
    vncticket: String,
}

impl Consoles {
    /// Every message that reached the node, without the first of a terminal.
    pub fn frames(&self) -> Vec<Vec<u8>> {
        self.inner.frames.lock().unwrap().clone()
    }

    pub fn close_all(&self) {
        self.inner.closed.send_modify(|times| *times += 1);
    }

    pub async fn wait_for_open(&self, count: usize) {
        let mut open = self.inner.open.subscribe();
        let wait = open.wait_for(|open| *open == count);
        tokio::time::timeout(std::time::Duration::from_secs(5), wait)
            .await
            .expect("the consoles did not open or close")
            .unwrap();
    }

    pub fn open(&self, screen: bool, query: &str, socket: WebSocketUpgrade) -> Response {
        let uri: Uri = format!("/?{query}").parse().unwrap();
        let Query(address) = Query::<Address>::try_from_uri(&uri).unwrap();
        if address.vncticket != TICKET || address.port != 5900 {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let consoles = self.clone();
        socket.on_upgrade(async move |socket| {
            consoles.inner.open.send_modify(|open| *open += 1);
            let mut closed = consoles.inner.closed.subscribe();
            tokio::select! {
                _ = closed.changed() => (),
                _ = consoles.run(socket, screen) => (),
            }
            consoles.inner.open.send_modify(|open| *open -= 1);
        })
    }

    async fn run(&self, mut socket: WebSocket, screen: bool) -> Option<()> {
        if screen {
            return self.vnc(socket).await;
        }
        let first = socket.recv().await?.ok()?.into_data().into();
        self.terminal(first, socket).await
    }

    async fn terminal(&self, first: Vec<u8>, mut socket: WebSocket) -> Option<()> {
        if first != format!("{USER}:{TICKET}\n").as_bytes() {
            return None;
        }
        send(&mut socket, format!("OK{PROMPT}").as_bytes()).await?;
        loop {
            let data = self.receive(&mut socket).await?;
            if data.starts_with(b"0:") {
                let text = data[2..].iter().position(|byte| *byte == b':')? + 3;
                let length: usize = str::from_utf8(&data[2..text - 1]).ok()?.parse().ok()?;
                // A length in characters and not in bytes would lose the end.
                send(&mut socket, data.get(text..text + length)?).await?;
            } else if !data.starts_with(b"1:") && data != b"2" {
                send(&mut socket, &data).await?;
            }
        }
    }

    /// Enough of RFB 3.8 for a browser to connect to an empty screen.
    async fn vnc(&self, mut socket: WebSocket) -> Option<()> {
        send(&mut socket, b"RFB 003.008\n").await?;
        self.receive(&mut socket).await?;
        send(&mut socket, &[1, 2]).await?;
        self.receive(&mut socket).await?;
        send(&mut socket, &[7; 16]).await?;
        self.receive(&mut socket).await?;
        send(&mut socket, &[0; 4]).await?;
        self.receive(&mut socket).await?;
        let mut screen = vec![0, 64, 0, 48, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0];
        screen.extend([0, 0, 0, 0, 0, 0, 5]);
        screen.extend(b"guest");
        send(&mut socket, &screen).await?;
        loop {
            self.receive(&mut socket).await?;
        }
    }

    async fn receive(&self, socket: &mut WebSocket) -> Option<Vec<u8>> {
        loop {
            match socket.recv().await?.ok()? {
                Message::Binary(data) => {
                    self.inner.frames.lock().unwrap().push(data.to_vec());
                    return Some(data.into());
                }
                Message::Text(data) => {
                    self.inner
                        .frames
                        .lock()
                        .unwrap()
                        .push(data.as_bytes().to_vec());
                    return Some(data.as_bytes().to_vec());
                }
                Message::Close(_) => return None,
                _ => (),
            }
        }
    }
}

async fn send(socket: &mut WebSocket, data: &[u8]) -> Option<()> {
    let message = Message::Binary(data.to_vec().into());
    socket.send(message).await.ok()
}
