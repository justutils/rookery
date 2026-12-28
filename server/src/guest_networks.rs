//! The network cards of a guest: reading them, and changing one without losing the rest.

use serde::{Deserialize, Serialize};

use crate::create::{Address, Wrong, addresses, check_addresses, check_bridge};
use crate::pve::{GuestConfig, GuestKind};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// The option of Proxmox, for example `net0`.
    pub name: String,
    pub mac: String,
    pub bridge: String,
    pub vlan: Option<u16>,
    /// Missing for a VM: the system inside has its addresses.
    #[serde(default)]
    pub v4: Option<Address>,
    #[serde(default)]
    pub v6: Option<Address>,
}

pub fn cards(kind: GuestKind, config: &GuestConfig) -> Vec<Card> {
    let number = |name: &str| name.strip_prefix("net")?.parse::<u32>().ok();
    let cards = config.values.iter();
    let mut cards: Vec<_> = cards
        .filter_map(|(name, value)| Some((number(name)?, card(kind, name, value))))
        .collect();
    cards.sort_by_key(|(number, _)| *number);
    cards.into_iter().map(|(_, card)| card).collect()
}

fn card(kind: GuestKind, name: &str, value: &str) -> Card {
    let option = |name: &str| {
        let mut options = value.split(',').filter_map(|part| part.split_once('='));
        options
            .find(|(found, _)| *found == name)
            .map(|(_, value)| value)
    };
    let container = kind == GuestKind::Container;
    let mac = match kind {
        GuestKind::Container => option("hwaddr"),
        // The model says it, for example `virtio=02:…`.
        GuestKind::Vm => {
            option("macaddr").or_else(|| Some(value.split(',').next()?.split_once('=')?.1))
        }
    };
    let address = |ip: &str, gateway: &str| match option(ip) {
        None | Some("manual") => Address::None,
        Some("dhcp") => Address::Dhcp,
        Some("auto") => Address::Auto,
        Some(address) => Address::Static {
            address: address.to_owned(),
            gateway: option(gateway).map(str::to_owned),
        },
    };
    Card {
        name: name.to_owned(),
        mac: mac.unwrap_or_default().to_owned(),
        bridge: option("bridge").unwrap_or_default().to_owned(),
        vlan: option("tag").and_then(|tag| tag.parse().ok()),
        v4: container.then(|| address("ip", "gw")),
        v6: container.then(|| address("ip6", "gw6")),
    }
}

/// The new text of a card. Only what differs is written again, so what Rookery does not show
/// stays as it was. The hardware address never changes.
pub fn change(kind: GuestKind, old: &str, card: &Card) -> Result<String, Wrong> {
    let before = self::card(kind, &card.name, old);
    let mut parts: Vec<String> = old.split(',').map(str::to_owned).collect();
    if card.bridge != before.bridge || card.vlan != before.vlan {
        check_bridge(&card.bridge, card.vlan)?;
        set(&mut parts, "bridge", Some(&card.bridge));
        let vlan = card.vlan.map(|vlan| vlan.to_string());
        set(&mut parts, "tag", vlan.as_deref());
    }
    let same = Address::None;
    if let Some(v4) = card
        .v4
        .as_ref()
        .filter(|_| card.v4 != before.v4 && before.v4.is_some())
    {
        check_addresses(v4, &same)?;
        set(&mut parts, "ip", None);
        set(&mut parts, "gw", None);
        add(&mut parts, &addresses(v4, &same));
    }
    if let Some(v6) = card
        .v6
        .as_ref()
        .filter(|_| card.v6 != before.v6 && before.v6.is_some())
    {
        check_addresses(&same, v6)?;
        set(&mut parts, "ip6", None);
        set(&mut parts, "gw6", None);
        add(&mut parts, &addresses(&same, v6));
    }
    Ok(parts.join(","))
}

fn set(parts: &mut Vec<String>, name: &str, value: Option<&str>) {
    let named = |part: &String| part.split_once('=').is_some_and(|(found, _)| found == name);
    match (parts.iter().position(named), value) {
        (Some(at), Some(value)) => parts[at] = format!("{name}={value}"),
        (Some(at), None) => {
            parts.remove(at);
        }
        (None, Some(value)) => parts.push(format!("{name}={value}")),
        (None, None) => {}
    }
}

fn add(parts: &mut Vec<String>, options: &str) {
    let options = options.split(',').filter(|option| !option.is_empty());
    parts.extend(options.map(str::to_owned));
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTAINER: &str = "name=eth0,bridge=vmbr0,firewall=1,gw=192.0.2.1,hwaddr=02:00:00:00:00:01,ip=192.0.2.21/24,ip6=manual,mtu=1400,rate=5,tag=20,type=veth";
    const VM: &str =
        "virtio=02:00:00:00:00:01,bridge=vmbr0,firewall=1,link_down=1,queues=4,tag=20,trunks=1;2";

    fn read(kind: GuestKind, text: &str) -> Card {
        card(kind, "net0", text)
    }

    #[test]
    fn cards_are_read() {
        let values = [("net10", VM), ("net2", CONTAINER), ("nets", "x")];
        let values = values.map(|(name, value)| (name.to_owned(), value.to_owned()));
        let config = GuestConfig {
            digest: String::new(),
            values: values.into(),
        };
        let cards = cards(GuestKind::Container, &config);
        let names: Vec<_> = cards.iter().map(|card| card.name.as_str()).collect();
        assert_eq!(names, ["net2", "net10"]);
        let fixed = Address::Static {
            address: "192.0.2.21/24".into(),
            gateway: Some("192.0.2.1".into()),
        };
        assert_eq!(cards[0].mac, "02:00:00:00:00:01");
        assert_eq!(
            (&cards[0].v4, &cards[0].v6),
            (&Some(fixed), &Some(Address::None))
        );
        let vm = read(GuestKind::Vm, VM);
        assert_eq!(
            (vm.mac.as_str(), vm.vlan, vm.v4),
            ("02:00:00:00:00:01", Some(20), None)
        );
    }

    #[test]
    fn card_keeps_unknown_options() {
        for (kind, text) in [(GuestKind::Container, CONTAINER), (GuestKind::Vm, VM)] {
            let mut card = read(kind, text);
            assert_eq!(change(kind, text, &card).unwrap(), text);
            card.bridge = "vmbr1".into();
            let expected = text.replace("vmbr0", "vmbr1");
            assert_eq!(change(kind, text, &card).unwrap(), expected);
        }
    }

    #[test]
    fn card_without_vlan_loses_the_tag() {
        for (kind, text) in [(GuestKind::Container, CONTAINER), (GuestKind::Vm, VM)] {
            let mut card = read(kind, text);
            card.vlan = None;
            let without = change(kind, text, &card).unwrap();
            assert_eq!(without, text.replace(",tag=20", ""));
            card.vlan = Some(30);
            assert_eq!(
                change(kind, &without, &card).unwrap(),
                format!("{without},tag=30")
            );
            card.vlan = Some(4095);
            assert_eq!(change(kind, text, &card), Err(Wrong::Vlan));
        }
    }

    #[test]
    fn addresses_change_alone() {
        let kind = GuestKind::Container;
        let mut card = read(kind, CONTAINER);
        card.v4 = Some(Address::Dhcp);
        let expected = CONTAINER
            .replace(",gw=192.0.2.1", "")
            .replace(",ip=192.0.2.21/24", "");
        assert_eq!(
            change(kind, CONTAINER, &card).unwrap(),
            format!("{expected},ip=dhcp")
        );
        card.v4 = Some(Address::Auto);
        assert_eq!(change(kind, CONTAINER, &card), Err(Wrong::Address));
        // The addresses of a VM are not on its card.
        let mut vm = read(GuestKind::Vm, VM);
        vm.v4 = Some(Address::Dhcp);
        assert_eq!(change(GuestKind::Vm, VM, &vm).unwrap(), VM);
    }

    #[test]
    fn nothing_is_added_to_a_card() {
        let mut card = read(GuestKind::Vm, VM);
        card.bridge = "vmbr1,firewall=0".into();
        assert_eq!(change(GuestKind::Vm, VM, &card), Err(Wrong::Bridge));
    }
}
