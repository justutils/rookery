//! The consoles of the small server: a terminal that repeats what it gets, and a VNC screen.

use std::sync::{Arc, Mutex};

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, WebSocketUpgrade};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};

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
    tmux: Mutex<Option<Tmux>>,
    /// What the program on the node writes. Each piece is one message.
    written: Mutex<Option<broadcast::Sender<Vec<u8>>>>,
    mark: Mutex<String>,
    /// How long the shell of root loses what is typed.
    deaf: Mutex<std::time::Duration>,
}

/// What a proxy opened.
#[derive(Clone, Copy, PartialEq)]
pub enum Behind {
    Guest,
    Screen,
    /// The shell of root on the node.
    Login,
    /// The program that installs the updates.
    Upgrade,
}

/// What the shell of root finds.
#[derive(Clone, Copy, PartialEq)]
pub enum Tmux {
    Missing,
    /// Without an installation in it.
    Empty,
    Busy,
    /// The shell never answers.
    Broken,
}

pub fn answers() -> [(&'static str, Value); 4] {
    let terminal = json!({ "user": USER, "ticket": TICKET, "port": 5900, "upid": "UPID:x" });
    let mut screen = terminal.clone();
    screen["password"] = json!(VNC_PASSWORD);
    screen["cert"] = json!("");
    [
        ("/nodes/node-a/lxc/102/termproxy", terminal.clone()),
        ("/nodes/node-a/termproxy", terminal.clone()),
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

    pub fn set_tmux(&self, tmux: Tmux) {
        *self.inner.tmux.lock().unwrap() = Some(tmux);
    }

    pub fn set_deaf(&self, time: std::time::Duration) {
        *self.inner.deaf.lock().unwrap() = time;
    }

    /// The program on the node writes something.
    pub fn write(&self, data: &[u8]) {
        let written = self.inner.written.lock().unwrap();
        written.as_ref().unwrap().send(data.to_vec()).unwrap();
    }

    /// The line of Rookery says how `tmux` ended.
    pub fn leave_tmux(&self, word: &str) {
        let mark = self.inner.mark.lock().unwrap().clone();
        self.set_tmux(if word == "end" {
            Tmux::Empty
        } else {
            Tmux::Busy
        });
        self.write(format!("[exited]\r\n{mark}-{word}\r\n").as_bytes());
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

    pub fn open(&self, behind: Behind, query: &str, socket: WebSocketUpgrade) -> Response {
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
                _ = consoles.run(socket, behind) => (),
            }
            consoles.inner.open.send_modify(|open| *open -= 1);
        })
    }

    async fn run(&self, mut socket: WebSocket, behind: Behind) -> Option<()> {
        if behind == Behind::Screen {
            return self.vnc(socket).await;
        }
        let first = socket.recv().await?.ok()?.into_data().into();
        match behind {
            Behind::Login | Behind::Upgrade => self.on_node(first, socket, behind).await,
            _ => self.terminal(first, socket).await,
        }
    }

    async fn on_node(&self, first: Vec<u8>, mut socket: WebSocket, behind: Behind) -> Option<()> {
        if first != format!("{USER}:{TICKET}\n").as_bytes() {
            return None;
        }
        let mut written = {
            let mut sender = self.inner.written.lock().unwrap();
            let sender = sender.get_or_insert_with(|| broadcast::channel(4096).0);
            sender.subscribe()
        };
        if behind == Behind::Upgrade {
            send(
                &mut socket,
                b"OKStarting system upgrade: apt-get dist-upgrade\r\n",
            )
            .await?;
        } else {
            send(&mut socket, b"OKroot@node-a:~# ").await?;
            let opened = std::time::Instant::now();
            loop {
                let data = self.receive(&mut socket).await?;
                if opened.elapsed() < *self.inner.deaf.lock().unwrap() {
                    continue;
                }
                let tmux = self.inner.tmux.lock().unwrap().unwrap_or(Tmux::Missing);
                if tmux == Tmux::Broken {
                    send(&mut socket, b"\x1b[1mChoose 1 or 2\x1b[0m\r\n").await?;
                    continue;
                }
                if data.ends_with(b"-ready\n") {
                    send(&mut socket, &data).await?;
                    let line = String::from_utf8(data).unwrap();
                    let (_, word) = line.split_once(" echo ").unwrap();
                    let answer = word.replace("\"\"", "").replace('\n', "\r\n");
                    send(&mut socket, answer.as_bytes()).await?;
                    continue;
                }
                if data.starts_with(b"0:") {
                    let line = String::from_utf8(data).unwrap();
                    let start = line.find("M=").unwrap() + 2;
                    let half = &line[start..start + 8];
                    let rest = line.find("\"$M\"").unwrap() + 4;
                    let mark = format!("{half}{}", &line[rest..rest + 8]);
                    *self.inner.mark.lock().unwrap() = mark.clone();
                    send(&mut socket, line.as_bytes()).await?;
                    let returns = line.contains("-gone");
                    let word = match tmux {
                        Tmux::Missing | Tmux::Broken => "none",
                        Tmux::Empty if returns => "gone",
                        Tmux::Empty | Tmux::Busy => "tmux",
                    };
                    let answer = format!("{mark}-{word}\r\n");
                    // In two pieces, as the network can do.
                    send(&mut socket, &answer.as_bytes()[..5]).await?;
                    send(&mut socket, &answer.as_bytes()[5..]).await?;
                    if word != "tmux" {
                        return None;
                    }
                    self.set_tmux(Tmux::Busy);
                    break;
                }
            }
        }
        loop {
            tokio::select! {
                data = written.recv() => send(&mut socket, &data.ok()?).await?,
                data = self.receive(&mut socket) => { data?; }
            }
        }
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
