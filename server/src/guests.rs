//! What Rookery says about a VM or a container. No network and no database here.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::pve::{GuestConfig, GuestKind, GuestStatus, Interface};

/// A guest that restarts is off for a moment, and that is no alarm.
pub(crate) const READINGS_BEFORE_ALARM: u32 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestMode {
    Always,
    #[default]
    OnDemand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestState {
    Running,
    Stopped,
    StoppedByUser,
    Alarm,
    /// Its node is not on, so nobody knows.
    Unknown,
}

/// A service that the network needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    Dns,
    Dhcp,
}

/// A web page of a guest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub address: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    pub name: String,
    pub mac: Option<String>,
    pub addresses: Vec<Address>,
    /// It exists only inside the guest, such as the bridge of Docker.
    pub inside: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub ip: IpAddr,
    /// It is written in the configuration.
    pub fixed: bool,
    /// When the guest last had it. Missing if nobody saw it yet.
    pub seen: Option<i64>,
}

/// Why no address is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressProblem {
    /// The guest agent is off in the configuration of the VM.
    NoAgent,
    AgentSilent,
    MissingPrivilege,
    NeverSeen,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GuestView {
    pub status: GuestStatus,
    /// Tells it from others that had or will have its ID. It is empty while nobody knows, and
    /// a text because JavaScript has no numbers this large.
    pub identity: String,
    /// Its system is, or can be, one that the agent knows.
    pub can_have_agent: bool,
    pub state: GuestState,
    pub mode: GuestMode,
    /// What counts: what the user chose, and what the agent found for the rest.
    pub labels: Vec<Label>,
    pub chosen: BTreeMap<Label, bool>,
    pub found: Vec<Label>,
    pub links: Vec<Link>,
    pub networks: Vec<Network>,
    pub address_problem: Option<AddressProblem>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NodeGuests {
    pub node_id: i64,
    /// When the list was read. Missing if it never was.
    pub at: Option<i64>,
    pub guests: Vec<GuestView>,
}

/// Proxmox knows the distribution of a container, and only the family of a VM.
pub fn can_have_agent(guest: &GuestStatus, system: Option<&str>) -> bool {
    let known = match (guest.kind, system) {
        (_, None) => true,
        (GuestKind::Container, Some(system)) => matches!(system, "debian" | "ubuntu" | "unmanaged"),
        (GuestKind::Vm, Some(system)) => matches!(system, "l26" | "other"),
    };
    known && !guest.template
}

pub fn next_state(
    node_online: bool,
    running: bool,
    mode: GuestMode,
    stopped_by_user: bool,
    stopped_readings: u32,
) -> GuestState {
    if !node_online {
        GuestState::Unknown
    } else if running {
        GuestState::Running
    } else if stopped_by_user {
        GuestState::StoppedByUser
    } else if mode == GuestMode::Always && stopped_readings >= READINGS_BEFORE_ALARM {
        GuestState::Alarm
    } else {
        GuestState::Stopped
    }
}

/// Proxmox gives the ID of a deleted guest to a new one. A renamed guest keeps its network cards.
pub fn is_same_guest(
    old: (GuestKind, &str, &[Network]),
    new: (GuestKind, &str, &GuestConfig),
) -> bool {
    let (old_kind, old_name, old_networks) = old;
    let (kind, name, config) = new;
    let known = |mac: &String| {
        let mut cards = old_networks.iter().filter(|network| !network.inside);
        cards.any(|network| network.mac.as_ref() == Some(mac))
    };
    let mut macs = configured(config).into_iter().filter_map(|card| card.mac);
    old_kind == kind && (old_name == name || macs.any(|mac| known(&mac)))
}

/// When Proxmox made the guest. Old ones do not say it.
pub fn born(config: &GuestConfig) -> Option<String> {
    let meta = config.values.get("meta")?.split(',');
    let mut meta = meta.filter_map(|part| part.split_once('='));
    let found = meta.find(|(name, _)| *name == "ctime");
    found.map(|(_, time)| time.to_owned())
}

/// Whether a guest with the same ID took the place of the known one, even with its name.
/// Without the time of its birth, the network cards tell.
pub fn is_replaced(old_born: Option<&str>, old: &[Network], config: &GuestConfig) -> bool {
    if old_born.is_some() {
        return old_born != born(config).as_deref();
    }
    let old = old.iter().filter(|network| !network.inside);
    let old: Vec<_> = old.filter_map(|network| network.mac.as_ref()).collect();
    let new = configured(config).into_iter().filter_map(|card| card.mac);
    !old.is_empty() && !new.into_iter().any(|mac| old.contains(&&mac))
}

/// Joins what the configuration says with what was seen from inside. `live` is missing when
/// nobody could look: what was seen before then stays, with its time.
pub fn networks(
    config: &GuestConfig,
    live: Option<&[Interface]>,
    before: &[Network],
    now: i64,
) -> Vec<Network> {
    let mut cards = configured(config);
    for card in &mut cards {
        let seen = live.into_iter().flatten();
        let seen: Vec<_> = seen
            .filter(|one| card.mac.as_ref() == Some(&one.mac))
            .flat_map(|one| outside(&one.addresses))
            .map(|ip| (ip, Some(now)))
            .collect();
        let seen = if seen.is_empty() {
            let old = before.iter().find(|old| !old.inside && old.mac == card.mac);
            let old = old.into_iter().flat_map(|old| &old.addresses);
            old.filter(|address| address.seen.is_some())
                .map(|address| (address.ip, address.seen))
                .collect()
        } else {
            seen
        };
        for (ip, seen) in seen {
            match card.addresses.iter_mut().find(|known| known.ip == ip) {
                Some(known) => known.seen = seen,
                None => card.addresses.push(Address {
                    ip,
                    fixed: false,
                    seen,
                }),
            }
        }
    }
    let inside: Vec<_> = match live {
        None => before.iter().filter(|old| old.inside).cloned().collect(),
        Some(live) => {
            let other = live
                .iter()
                .filter(|one| !cards.iter().any(|card| card.mac.as_ref() == Some(&one.mac)));
            other
                .map(|one| Network {
                    name: one.name.clone(),
                    mac: Some(one.mac.clone()).filter(|mac| !mac.is_empty()),
                    addresses: outside(&one.addresses)
                        .map(|ip| Address {
                            ip,
                            fixed: false,
                            seen: Some(now),
                        })
                        .collect(),
                    inside: true,
                })
                .filter(|card| !card.addresses.is_empty())
                .collect()
        }
    };
    cards.extend(inside);
    cards
}

/// The addresses that something else can reach.
fn outside(addresses: &[IpAddr]) -> impl Iterator<Item = IpAddr> {
    addresses
        .iter()
        .copied()
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified() && !is_link_local(ip))
}

fn is_link_local(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

/// The cards in the configuration, with their fixed addresses.
fn configured(config: &GuestConfig) -> Vec<Network> {
    let numbered = |prefix: &str, name: &str| name.strip_prefix(prefix)?.parse::<u32>().ok();
    let values = config.values.iter();
    let mut cards: Vec<_> = values
        .filter_map(|(name, value)| Some((numbered("net", name)?, value)))
        .collect();
    cards.sort_by_key(|(number, _)| *number);
    cards
        .into_iter()
        .map(|(number, value)| {
            let parts = || value.split(',').filter_map(|part| part.split_once('='));
            let find = |wanted: &str| parts().find(|(key, _)| *key == wanted);
            let name = find("name").map(|(_, name)| name.to_owned());
            // On VMs the address is in another option, and only with cloud-init.
            let cloud = config.values.get(&format!("ipconfig{number}"));
            let cloud = cloud.into_iter().flat_map(|text| text.split(','));
            let fixed = parts().chain(cloud.filter_map(|part| part.split_once('=')));
            Network {
                name: name.unwrap_or_else(|| format!("net{number}")),
                mac: parts()
                    .find(|(_, value)| is_mac(value))
                    .map(|(_, mac)| mac.to_ascii_uppercase()),
                addresses: fixed
                    .filter(|(key, _)| matches!(*key, "ip" | "ip6"))
                    .filter_map(|(_, value)| value.split('/').next()?.parse().ok())
                    .map(|ip| Address {
                        ip,
                        fixed: true,
                        seen: None,
                    })
                    .collect(),
                inside: false,
            }
        })
        .collect()
}

fn is_mac(text: &str) -> bool {
    let pair = |part: &str| part.len() == 2 && part.chars().all(|c| c.is_ascii_hexdigit());
    text.len() == 17 && text.split(':').all(pair)
}

/// Whether the VM lets the host talk to its guest agent.
pub fn has_agent(config: &GuestConfig) -> bool {
    let first = config
        .values
        .get("agent")
        .and_then(|text| text.split(',').next());
    first.is_some_and(|text| matches!(text, "1" | "enabled=1"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use GuestMode::*;

    const MAC: &str = "02:00:00:00:00:01";

    fn config(options: &[(&str, &str)]) -> GuestConfig {
        let options = options.iter();
        GuestConfig {
            digest: String::new(),
            values: options
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        }
    }

    fn seen(name: &str, mac: &str, addresses: &[&str]) -> Interface {
        Interface {
            name: name.into(),
            mac: mac.into(),
            addresses: addresses.iter().map(|ip| ip.parse().unwrap()).collect(),
        }
    }

    /// Each card as "name address/fixed/seen ...".
    fn text(cards: &[Network]) -> Vec<String> {
        cards
            .iter()
            .map(|card| {
                let mut line = card.name.clone();
                for address in &card.addresses {
                    let kind = if address.fixed { "fixed" } else { "seen" };
                    let time = address.seen.unwrap_or_default();
                    line += &format!(" {}/{kind}/{time}", address.ip);
                }
                line
            })
            .collect()
    }

    fn dhcp() -> GuestConfig {
        config(&[(
            "net0",
            "name=eth0,bridge=vmbr0,hwaddr=02:00:00:00:00:01,ip=dhcp",
        )])
    }

    #[test]
    fn states() {
        for (online, running, mode, by_user, readings, wanted) in [
            (false, true, Always, false, 9, GuestState::Unknown),
            (true, true, Always, true, 0, GuestState::Running),
            (true, false, Always, true, 9, GuestState::StoppedByUser),
            (true, false, Always, false, 2, GuestState::Stopped),
            (true, false, Always, false, 3, GuestState::Alarm),
            (true, false, OnDemand, false, 9, GuestState::Stopped),
        ] {
            let state = next_state(online, running, mode, by_user, readings);
            assert_eq!(state, wanted);
        }
    }

    #[test]
    fn networks_join_by_mac() {
        let config = config(&[
            ("net10", "virtio=02:00:00:00:00:0A,bridge=vmbr1"),
            ("net2", "virtio=02:00:00:00:00:01,bridge=vmbr0"),
            ("ipconfig2", "ip=192.0.2.5/24,gw=192.0.2.1,ip6=auto"),
        ]);
        let live = [
            seen("ens19", "02:00:00:00:00:0A", &["192.0.2.9"]),
            seen("ens18", MAC, &["192.0.2.5", "2001:db8::5"]),
        ];
        let cards = networks(&config, Some(&live), &[], 7);
        assert_eq!(
            text(&cards),
            [
                "net2 192.0.2.5/fixed/7 2001:db8::5/seen/7",
                "net10 192.0.2.9/seen/7"
            ]
        );
        assert_eq!(cards[0].mac.as_deref(), Some(MAC));
    }

    #[test]
    fn docker_cards_are_inside() {
        let live = [
            seen("eth0", MAC, &["192.0.2.9"]),
            seen("docker0", "02:00:00:00:00:F1", &["198.51.100.1"]),
            seen("veth1", "02:00:00:00:00:F2", &[]),
        ];
        let cards = networks(&dhcp(), Some(&live), &[], 7);
        assert_eq!(
            text(&cards),
            ["eth0 192.0.2.9/seen/7", "docker0 198.51.100.1/seen/7"]
        );
        assert_eq!((cards[0].inside, cards[1].inside), (false, true));
    }

    #[test]
    fn off_guest_keeps_its_last_address() {
        let live = [seen("eth0", MAC, &["192.0.2.9"])];
        let before = networks(&dhcp(), Some(&live), &[], 7);
        let after = networks(&dhcp(), None, &before, 50);
        assert_eq!(text(&after), ["eth0 192.0.2.9/seen/7"]);
        // While it starts, it has no address yet.
        let starting = [seen("eth0", MAC, &["fe80::1"])];
        let after = networks(&dhcp(), Some(&starting), &before, 50);
        assert_eq!(text(&after), ["eth0 192.0.2.9/seen/7"]);
        // A new one takes the place of the old one.
        let live = [seen("eth0", MAC, &["192.0.2.10"])];
        let after = networks(&dhcp(), Some(&live), &before, 50);
        assert_eq!(text(&after), ["eth0 192.0.2.10/seen/50"]);
    }

    #[test]
    fn removed_fixed_address_goes_away() {
        let fixed = config(&[("net0", "name=eth0,hwaddr=02:00:00:00:00:01,ip=192.0.2.5/24")]);
        let before = networks(&fixed, None, &[], 7);
        assert_eq!(text(&before), ["eth0 192.0.2.5/fixed/0"]);
        assert_eq!(text(&networks(&dhcp(), None, &before, 9)), ["eth0"]);
    }

    #[test]
    fn loopback_is_dropped() {
        let live = [
            seen("lo", "00:00:00:00:00:00", &["127.0.0.1", "::1"]),
            seen("eth0", MAC, &["192.0.2.9", "fe80::1", "169.254.1.1"]),
        ];
        let cards = networks(&dhcp(), Some(&live), &[], 7);
        assert_eq!(text(&cards), ["eth0 192.0.2.9/seen/7"]);
    }

    #[test]
    fn knows_a_renamed_guest_from_a_new_one() {
        let networks = networks(&dhcp(), None, &[], 0);
        let old = (GuestKind::Container, "old", networks.as_slice());
        let other = config(&[("net0", "name=eth0,hwaddr=02:00:00:00:00:99")]);
        for (kind, name, config, wanted) in [
            (GuestKind::Container, "old", &other, true),
            (GuestKind::Container, "new", &dhcp(), true),
            (GuestKind::Container, "new", &other, false),
            (GuestKind::Vm, "old", &dhcp(), false),
        ] {
            assert_eq!(is_same_guest(old, (kind, name, config)), wanted, "{name}");
        }
    }

    #[test]
    fn agent_can_be_on_in_two_ways() {
        for (value, wanted) in [
            ("1", true),
            ("enabled=1,fstrim_cloned_disks=1", true),
            ("0", false),
            ("enabled=0", false),
        ] {
            assert_eq!(has_agent(&config(&[("agent", value)])), wanted);
        }
        assert!(!has_agent(&config(&[])));
    }
}
