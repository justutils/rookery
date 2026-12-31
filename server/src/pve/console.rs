//! The consoles of a node and of its guests, as Proxmox gives them to its own pages.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use rustls::pki_types::ServerName;
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::error::Error as SocketError;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Bytes, Message};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};

use super::fingerprint::Pin;
use super::{GuestConfig, GuestId, GuestKind, PveClient, PveError};

/// Proxmox waits as long for someone to connect.
const TIMEOUT: Duration = Duration::from_secs(10);
/// The longest message that Proxmox accepts.
pub const FRAME: usize = 128 * 1024;

pub type NodeSocket = WebSocketStream<TlsStream<TcpStream>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Terminal,
    Vnc,
}

/// A console that the node accepted.
pub struct Console {
    pub screen: Screen,
    /// What the VM asks inside VNC. It works once.
    pub password: Option<String>,
    /// What a terminal wrote right after it accepted the ticket.
    pub first: Bytes,
    pub socket: NodeSocket,
}

/// It has no `Debug`: the ticket must not end in a log.
#[derive(Deserialize)]
struct Ticket {
    user: String,
    ticket: String,
    #[serde(deserialize_with = "super::types::perl_number")]
    port: u32,
    password: Option<String>,
}

impl PveClient {
    pub async fn open_console(&self, node: &str, guest: GuestId) -> Result<Console, PveError> {
        tokio::time::timeout(TIMEOUT, self.console(node, guest))
            .await
            .unwrap_or_else(|_| Err(PveError::Unreachable("no answer in time".to_owned())))
    }

    /// Starts the installation of the updates. Only root can.
    pub async fn open_upgrade(&self, node: &str) -> Result<Console, PveError> {
        self.open_on_node(node, "upgrade").await
    }

    /// The shell of root. Only root can.
    pub async fn open_login(&self, node: &str) -> Result<Console, PveError> {
        self.open_on_node(node, "login").await
    }

    async fn open_on_node(&self, node: &str, command: &str) -> Result<Console, PveError> {
        let opening = async {
            let path = format!("/nodes/{node}");
            let form = [("cmd", command)];
            let ticket: Ticket = self.ask(&format!("{path}/termproxy"), &form).await?;
            let mut socket = self
                .connect(&format!("{path}/vncwebsocket"), &ticket)
                .await?;
            Ok(Console {
                screen: Screen::Terminal,
                password: None,
                first: log_in(&mut socket, &ticket).await?,
                socket,
            })
        };
        tokio::time::timeout(TIMEOUT, opening)
            .await
            .unwrap_or_else(|_| Err(PveError::Unreachable("no answer in time".to_owned())))
    }

    async fn console(&self, node: &str, guest: GuestId) -> Result<Console, PveError> {
        let screen = match guest.kind {
            GuestKind::Container => Screen::Terminal,
            GuestKind::Vm => screen_of(&self.running_config(node, guest).await?),
        };
        let path = super::client::guest_path(node, guest);
        let ticket: Ticket = match screen {
            Screen::Terminal => self.ask(&format!("{path}/termproxy"), &[]).await?,
            Screen::Vnc => {
                // Older versions give a password only when asked, and the ticket without it.
                let form = [("websocket", "1"), ("generate-password", "1")];
                self.ask(&format!("{path}/vncproxy"), &form).await?
            }
        };
        let mut socket = self
            .connect(&format!("{path}/vncwebsocket"), &ticket)
            .await?;
        let (password, first) = match screen {
            Screen::Terminal => (None, log_in(&mut socket, &ticket).await?),
            Screen::Vnc => {
                let missing = || PveError::Invalid("the VM gave no VNC password".to_owned());
                let password = ticket
                    .password
                    .filter(|password| *password != ticket.ticket);
                (Some(password.ok_or_else(missing)?), Bytes::new())
            }
        };
        Ok(Console {
            screen,
            password,
            first,
            socket,
        })
    }

    /// The certificate is checked again, before the ticket and the token are sent.
    async fn connect(&self, path: &str, ticket: &Ticket) -> Result<NodeSocket, PveError> {
        let invalid = |error: &dyn std::fmt::Display| PveError::Invalid(error.to_string());
        let mut url = Url::parse(&self.address(path)).map_err(|error| invalid(&error))?;
        url.query_pairs_mut()
            .append_pair("port", &ticket.port.to_string())
            .append_pair("vncticket", &ticket.ticket);
        let mut request = url
            .as_str()
            .replacen("https", "wss", 1)
            .into_client_request()
            .map_err(|_| PveError::Invalid("the address of the console".to_owned()))?;
        request.headers_mut().extend(self.credentials());

        let host = url.host_str().unwrap_or_default();
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let port = url.port_or_known_default().unwrap_or(8006);
        let name = ServerName::try_from(host.to_owned()).map_err(|error| invalid(&error))?;
        let unreachable = |error: std::io::Error| PveError::Unreachable(error.to_string());
        let stream = TcpStream::connect((host, port))
            .await
            .map_err(unreachable)?;
        // Each key must leave at once.
        stream.set_nodelay(true).map_err(unreachable)?;
        let pin = Pin::new(Some(self.fingerprint()));
        let tls = TlsConnector::from(Arc::new(pin.tls_config()?));
        let stream = tls.connect(name, stream).await.map_err(|error| {
            pin.refused().map_or_else(
                || unreachable(error),
                |found| PveError::FingerprintMismatch { found },
            )
        })?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(8 * FRAME))
            .max_frame_size(Some(8 * FRAME));
        let connected = client_async_with_config(request, stream, Some(config)).await;
        connected
            .map(|(socket, _)| socket)
            .map_err(|error| match error {
                SocketError::Http(answer) => match answer.status().as_u16() {
                    401 => PveError::Unauthorized,
                    403 => PveError::Forbidden("Proxmox refused the console".to_owned()),
                    status => PveError::Api {
                        status,
                        message: "the console did not open".to_owned(),
                    },
                },
                // The text of an error could repeat the address, which has the ticket.
                _ => PveError::Unreachable("the console did not open".to_owned()),
            })
    }
}

/// A VM with a serial port in place of the screen has a terminal.
fn screen_of(config: &GuestConfig) -> Screen {
    let vga = config.values.get("vga").map_or("", String::as_str);
    let is_serial = |option: &str| {
        let kind = option.strip_prefix("type=").unwrap_or(option);
        kind.strip_prefix("serial")
            .is_some_and(|number| number.parse::<u8>().is_ok())
    };
    if vga.split(',').any(is_serial) {
        Screen::Terminal
    } else {
        Screen::Vnc
    }
}

/// Gives the ticket to the terminal, and returns what comes after its "OK".
async fn log_in(socket: &mut NodeSocket, ticket: &Ticket) -> Result<Bytes, PveError> {
    let refused = || PveError::Invalid("the terminal did not accept the ticket".to_owned());
    let first = format!("{}:{}\n", ticket.user, ticket.ticket);
    socket
        .send(Message::binary(first))
        .await
        .map_err(|_| refused())?;
    let mut answer = Vec::new();
    while answer.len() < 2 {
        match socket.next().await {
            Some(Ok(message @ (Message::Binary(_) | Message::Text(_)))) => {
                answer.extend_from_slice(&message.into_data());
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => (),
            _ => return Err(refused()),
        }
    }
    let rest = answer.strip_prefix(b"OK").ok_or_else(refused)?;
    Ok(Bytes::copy_from_slice(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_port_is_a_terminal() {
        for (vga, screen) in [
            (None, Screen::Vnc),
            (Some("std"), Screen::Vnc),
            (Some("virtio,memory=64"), Screen::Vnc),
            (Some("serial0"), Screen::Terminal),
            (Some("type=serial3,memory=16"), Screen::Terminal),
            (Some("serial"), Screen::Vnc),
        ] {
            let values = vga.map(|vga| ("vga".to_owned(), vga.to_owned()));
            let config = GuestConfig {
                digest: String::new(),
                values: values.into_iter().collect(),
            };
            assert_eq!(screen_of(&config), screen, "{vga:?}");
        }
    }
}
