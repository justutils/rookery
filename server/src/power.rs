//! Turns nodes on, off, and on again.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

use crate::AppState;
use crate::nodes::parse_mac;
use crate::poller::{Acting, NodeView};
use crate::pve::NodeCommand;
use crate::state::{ErrorReason, Event, Transition, View};

/// Wake-on-LAN has no answer, so a lost packet would go unnoticed.
const COPIES: usize = 3;

#[derive(Debug, thiserror::Error)]
pub enum PowerError {
    #[error("This server is already turning on or off")]
    Busy,
    #[error("This server is already on")]
    AlreadyOn,
    #[error("This server is installing updates. Turning it off now could damage it")]
    Updating,
    #[error("A guest of this server is installing updates. Wait for its end")]
    GuestUpdating,
    #[error("Add the MAC address of this server to turn it on from here")]
    NoMac,
    #[error("Cannot send the wake-up packet: {0}")]
    Network(#[from] io::Error),
}

pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut packet = [0xff; 102];
    for copy in packet[6..].as_chunks_mut::<6>().0 {
        *copy = mac;
    }
    packet
}

pub fn send_wol(mac: [u8; 6], broadcast: SocketAddr) -> io::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    let packet = magic_packet(mac);
    for _ in 0..COPIES {
        socket.send_to(&packet, broadcast)?;
    }
    Ok(())
}

pub async fn start(state: &AppState, mut acting: Acting) -> anyhow::Result<NodeView> {
    not_busy(&acting)?;
    // A node that refuses the token still answers, so it is on.
    if matches!(
        acting.view(),
        View::Online { .. } | View::Error(ErrorReason::Problem(_))
    ) {
        return Err(PowerError::AlreadyOn.into());
    }
    let node = acting.node();
    let mac = node.mac.as_deref().and_then(|mac| parse_mac(mac).ok());
    let mac = mac.ok_or(PowerError::NoMac)?;
    let address = node.broadcast.unwrap_or(Ipv4Addr::BROADCAST);
    send_wol(mac, SocketAddr::from((address, state.config.wake_port)))
        .map_err(PowerError::Network)?;
    acting.apply(Event::Requested(Transition::Starting)).await;
    Ok(acting.node_view())
}

pub async fn stop(
    state: &AppState,
    mut acting: Acting,
    command: NodeCommand,
) -> anyhow::Result<NodeView> {
    not_busy(&acting)?;
    let node = acting.node().clone();
    if state.is_upgrading(node.id) {
        return Err(PowerError::Updating.into());
    }
    if state.jobs.is_updating(node.id, None) {
        return Err(PowerError::GuestUpdating.into());
    }
    let client = state.nodes.client(node.id).await?;
    let request = Event::Requested(match command {
        NodeCommand::Shutdown => Transition::Stopping,
        NodeCommand::Reboot => Transition::Rebooting,
    });
    if node.hosts_panel {
        // Rookery stops with this node, maybe before it reads the answer.
        let before = acting.state();
        acting.apply(request).await;
        if let Err(error) = client.node_command(&node.pve_node, command).await {
            acting.undo(before).await;
            return Err(error.into());
        }
    } else {
        client.node_command(&node.pve_node, command).await?;
        acting.apply(request).await;
    }
    Ok(acting.node_view())
}

fn not_busy(acting: &Acting) -> Result<(), PowerError> {
    match acting.view() {
        View::Starting | View::Stopping | View::Rebooting => Err(PowerError::Busy),
        _ => Ok(()),
    }
}
