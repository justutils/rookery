//! New guests: what the page sends, its checks, and the options of Proxmox they become.

use std::fmt::Write;
use std::net::{Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};

use crate::guest_settings::is_host_name;
use crate::pve::is_storage_name;
use crate::secrets::Secret;

const LEAST_MEMORY: u32 = 16;
const LEAST_PASSWORD: usize = 5;
const MOST_DEVICES: usize = 16;

/// The address that a guest gets on its card.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Address {
    #[default]
    None,
    Dhcp,
    /// Only for IPv6: the network says it.
    Auto,
    Static {
        /// With the size of the network, for example `192.0.2.21/24`.
        address: String,
        #[serde(default)]
        gateway: Option<String>,
    },
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Net {
    pub bridge: String,
    #[serde(default)]
    pub vlan: Option<u16>,
    #[serde(default)]
    pub v4: Address,
    #[serde(default)]
    pub v6: Address,
}

/// What only `root@pam` can turn on. Nesting is not one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Keyctl,
    Fuse,
    Mknod,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NewContainer {
    pub vmid: u32,
    pub name: String,
    pub template: String,
    pub password: Secret,
    pub ssh_keys: String,
    pub storage: String,
    pub disk_gib: u32,
    /// `None` for all of them.
    pub cores: Option<u32>,
    pub memory: u32,
    pub swap: u32,
    pub net: Net,
    pub start_at_boot: bool,
    pub nesting: bool,
    pub start: bool,
    pub privileged: bool,
    pub devices: Vec<String>,
    pub features: Vec<Feature>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NewVm {
    pub vmid: u32,
    pub name: String,
    pub iso: Option<String>,
    pub os: Os,
    pub storage: String,
    pub disk_gib: u32,
    pub cores: u32,
    pub memory: u32,
    pub bridge: String,
    pub vlan: Option<u16>,
    pub uefi: bool,
    pub start_at_boot: bool,
    pub start: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Os {
    #[default]
    Linux,
    Other,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NewClone {
    pub vmid: u32,
    pub name: String,
    pub template: u32,
    /// The storage of a full copy. Without it the disks stay linked to the template.
    pub full: Option<String>,
    pub grow: Option<Grow>,
    pub cores: Option<u32>,
    pub memory: Option<u32>,
    pub cloud: Option<Cloud>,
    pub start_at_boot: bool,
    pub start: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grow {
    pub disk: String,
    pub gib: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Cloud {
    /// Empty for the one of the template.
    pub user: String,
    /// Empty for the ones of the template.
    pub ssh_keys: String,
    pub v4: Address,
    pub v6: Address,
}

/// The field that cannot be as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Wrong {
    Id,
    Name,
    Template,
    Password,
    Keys,
    /// Neither a password nor a key: nobody could log in.
    NoWayIn,
    Storage,
    Disk,
    Cores,
    Memory,
    Bridge,
    Vlan,
    Address,
    Gateway,
    /// The same, for IPv6.
    Address6,
    Gateway6,
    Mount,
    Device,
    Features,
    User,
}

type Options = Vec<(String, String)>;

fn option(options: &mut Options, name: &str, value: impl ToString) {
    options.push((name.to_owned(), value.to_string()));
}

fn flag(yes: bool) -> u8 {
    u8::from(yes)
}

fn ensure(good: bool, wrong: Wrong) -> Result<(), Wrong> {
    if good { Ok(()) } else { Err(wrong) }
}

impl NewContainer {
    /// Proxmox refuses these to every token.
    pub fn needs_root(&self) -> bool {
        self.privileged || !self.devices.is_empty() || !self.features.is_empty()
    }

    pub fn check(&self) -> Result<(), Wrong> {
        check_new(self.vmid, &self.name)?;
        ensure(is_volume(&self.template, "vztmpl"), Wrong::Template)?;
        let password = self.password.as_str();
        let plain = !password.contains(char::is_control);
        let long = password.is_empty() || password.chars().count() >= LEAST_PASSWORD;
        ensure(plain && long, Wrong::Password)?;
        check_keys(&self.ssh_keys)?;
        let way_in = !password.is_empty() || !keys(&self.ssh_keys).is_empty();
        ensure(way_in, Wrong::NoWayIn)?;
        check_disk(&self.storage, self.disk_gib)?;
        ensure(self.cores != Some(0), Wrong::Cores)?;
        ensure(self.memory >= LEAST_MEMORY, Wrong::Memory)?;
        check_bridge(&self.net.bridge, self.net.vlan)?;
        check_addresses(&self.net.v4, &self.net.v6)?;
        check_devices(&self.devices)?;
        check_features(self.privileged, &self.features)
    }

    pub fn options(&self) -> Options {
        let mut all = Options::new();
        option(&mut all, "vmid", self.vmid);
        option(&mut all, "hostname", &self.name);
        option(&mut all, "ostemplate", &self.template);
        if !self.password.as_str().is_empty() {
            option(&mut all, "password", self.password.as_str());
        }
        let keys = keys(&self.ssh_keys);
        if !keys.is_empty() {
            option(&mut all, "ssh-public-keys", keys.join("\n"));
        }
        let rootfs = format!("{}:{}", self.storage, self.disk_gib);
        option(&mut all, "rootfs", rootfs);
        if let Some(cores) = self.cores {
            option(&mut all, "cores", cores);
        }
        option(&mut all, "memory", self.memory);
        option(&mut all, "swap", self.swap);
        let mut card = format!("name=eth0,bridge={},firewall=1", self.net.bridge);
        if let Some(vlan) = self.net.vlan {
            let _ = write!(card, ",tag={vlan}");
        }
        card.push_str(&addresses(&self.net.v4, &self.net.v6));
        option(&mut all, "net0", card);
        option(&mut all, "onboot", flag(self.start_at_boot));
        option(&mut all, "unprivileged", flag(!self.privileged));
        let features = features(self.nesting, &self.features);
        if !features.is_empty() {
            option(&mut all, "features", features);
        }
        for (index, device) in self.devices.iter().enumerate() {
            option(&mut all, &format!("dev{index}"), device);
        }
        option(&mut all, "start", flag(self.start));
        all
    }
}

impl NewVm {
    pub fn check(&self) -> Result<(), Wrong> {
        check_new(self.vmid, &self.name)?;
        let iso = self.iso.as_deref();
        ensure(iso.is_none_or(|iso| is_volume(iso, "iso")), Wrong::Template)?;
        check_disk(&self.storage, self.disk_gib)?;
        ensure(self.cores > 0, Wrong::Cores)?;
        ensure(self.memory >= LEAST_MEMORY, Wrong::Memory)?;
        check_bridge(&self.bridge, self.vlan)
    }

    /// The same choices as the form of Proxmox.
    pub fn options(&self) -> Options {
        let mut all = Options::new();
        option(&mut all, "vmid", self.vmid);
        option(&mut all, "name", &self.name);
        let os = match self.os {
            Os::Linux => "l26",
            Os::Other => "other",
        };
        option(&mut all, "ostype", os);
        option(&mut all, "cpu", "x86-64-v2-AES");
        option(&mut all, "sockets", 1);
        option(&mut all, "cores", self.cores);
        option(&mut all, "memory", self.memory);
        option(&mut all, "scsihw", "virtio-scsi-single");
        let disk = format!("{}:{},iothread=1", self.storage, self.disk_gib);
        option(&mut all, "scsi0", disk);
        let mut boot = "order=scsi0".to_owned();
        if let Some(iso) = &self.iso {
            option(&mut all, "ide2", format!("{iso},media=cdrom"));
            boot.push_str(";ide2");
        }
        option(&mut all, "boot", boot);
        let tag = self
            .vlan
            .map_or(String::new(), |vlan| format!(",tag={vlan}"));
        let card = format!("virtio,bridge={},firewall=1{tag}", self.bridge);
        option(&mut all, "net0", card);
        if self.uefi {
            option(&mut all, "bios", "ovmf");
            option(&mut all, "machine", "q35");
            let disk = format!("{}:1,efitype=4m,pre-enrolled-keys=1", self.storage);
            option(&mut all, "efidisk0", disk);
        }
        option(&mut all, "agent", 1);
        option(&mut all, "onboot", flag(self.start_at_boot));
        option(&mut all, "start", flag(self.start));
        all
    }
}

impl NewClone {
    pub fn check(&self) -> Result<(), Wrong> {
        check_new(self.vmid, &self.name)?;
        let full = self.full.as_deref();
        ensure(full.is_none_or(is_storage_name), Wrong::Storage)?;
        if let Some(grow) = &self.grow {
            ensure(grow.gib > 0 && is_vm_disk(&grow.disk), Wrong::Disk)?;
        }
        ensure(self.cores != Some(0), Wrong::Cores)?;
        let memory = self.memory.unwrap_or(LEAST_MEMORY);
        ensure(memory >= LEAST_MEMORY, Wrong::Memory)?;
        let Some(cloud) = &self.cloud else {
            return Ok(());
        };
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        ensure(cloud.user.chars().all(plain), Wrong::User)?;
        check_keys(&cloud.ssh_keys)?;
        check_addresses(&cloud.v4, &cloud.v6)
    }

    pub fn clone_options(&self) -> Options {
        let mut all = Options::new();
        option(&mut all, "newid", self.vmid);
        option(&mut all, "name", &self.name);
        if let Some(storage) = &self.full {
            option(&mut all, "full", 1);
            option(&mut all, "storage", storage);
        }
        all
    }

    /// What to change once the copy is there.
    pub fn settings(&self) -> Options {
        let mut all = Options::new();
        if let Some(cores) = self.cores {
            option(&mut all, "cores", cores);
        }
        if let Some(memory) = self.memory {
            option(&mut all, "memory", memory);
        }
        // The template can have it on.
        option(&mut all, "onboot", flag(self.start_at_boot));
        if let Some(cloud) = &self.cloud {
            if !cloud.user.is_empty() {
                option(&mut all, "ciuser", &cloud.user);
            }
            let keys = keys(&cloud.ssh_keys);
            if !keys.is_empty() {
                // Proxmox wants it encoded, besides the encoding of the request.
                option(&mut all, "sshkeys", percent_encode(&keys.join("\n")));
            }
            let addresses = addresses(&cloud.v4, &cloud.v6);
            if let Some(addresses) = addresses.strip_prefix(',') {
                option(&mut all, "ipconfig0", addresses);
            }
        }
        all
    }
}

fn check_new(vmid: u32, name: &str) -> Result<(), Wrong> {
    ensure((100..=999_999_999).contains(&vmid), Wrong::Id)?;
    ensure(is_host_name(name), Wrong::Name)
}

fn check_disk(storage: &str, gib: u32) -> Result<(), Wrong> {
    ensure(is_storage_name(storage), Wrong::Storage)?;
    ensure(gib > 0, Wrong::Disk)
}

/// Commas and equals signs would add options to the card.
pub fn check_bridge(bridge: &str, vlan: Option<u16>) -> Result<(), Wrong> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let good = !bridge.is_empty() && bridge.len() <= 15 && bridge.chars().all(plain);
    ensure(good, Wrong::Bridge)?;
    let good = vlan.is_none_or(|vlan| (1..=4094).contains(&vlan));
    ensure(good, Wrong::Vlan)
}

pub fn check_addresses(v4: &Address, v6: &Address) -> Result<(), Wrong> {
    ensure(*v4 != Address::Auto, Wrong::Address)?;
    check_address::<Ipv4Addr>(v4, 32, [Wrong::Address, Wrong::Gateway])?;
    check_address::<Ipv6Addr>(v6, 128, [Wrong::Address6, Wrong::Gateway6])
}

fn check_address<T: std::str::FromStr>(
    address: &Address,
    most: u8,
    [wrong, wrong_gateway]: [Wrong; 2],
) -> Result<(), Wrong> {
    let Address::Static { address, gateway } = address else {
        return Ok(());
    };
    let (ip, size) = address.split_once('/').ok_or(wrong)?;
    let digits = size.bytes().all(|b| b.is_ascii_digit());
    let size: u8 = size.parse().map_err(|_| wrong)?;
    let good = digits && ip.parse::<T>().is_ok() && (1..=most).contains(&size);
    ensure(good, wrong)?;
    let gateway = gateway.as_deref();
    let good = gateway.is_none_or(|gateway| gateway.parse::<T>().is_ok());
    ensure(good, wrong_gateway)
}

/// The part of a card that says the addresses, with a comma before each one.
pub fn addresses(v4: &Address, v6: &Address) -> String {
    let mut text = String::new();
    for (address, ip, gw) in [(v4, "ip", "gw"), (v6, "ip6", "gw6")] {
        let _ = match address {
            Address::None => Ok(()),
            Address::Dhcp => write!(text, ",{ip}=dhcp"),
            Address::Auto => write!(text, ",{ip}=auto"),
            Address::Static { address, gateway } => match gateway {
                Some(gateway) => write!(text, ",{ip}={address},{gw}={gateway}"),
                None => write!(text, ",{ip}={address}"),
            },
        };
    }
    text
}

pub fn check_devices(devices: &[String]) -> Result<(), Wrong> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/-_.:+@".contains(c);
    let good = |device: &String| {
        let path = device.strip_prefix("/dev/");
        path.is_some_and(|path| {
            path.chars().all(plain) && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        })
    };
    let once = (1..devices.len()).all(|at| !devices[..at].contains(&devices[at]));
    ensure(
        devices.len() <= MOST_DEVICES && once && devices.iter().all(good),
        Wrong::Device,
    )
}

/// These two mean something only without the privileges of root.
pub fn check_features(privileged: bool, features: &[Feature]) -> Result<(), Wrong> {
    let only_without = [Feature::Keyctl, Feature::Mknod];
    let clash = privileged && features.iter().any(|one| only_without.contains(one));
    ensure(!clash, Wrong::Features)
}

pub fn features(nesting: bool, features: &[Feature]) -> String {
    let all = [
        (nesting, "nesting=1"),
        (features.contains(&Feature::Keyctl), "keyctl=1"),
        (features.contains(&Feature::Fuse), "fuse=1"),
        (features.contains(&Feature::Mknod), "mknod=1"),
    ];
    let on: Vec<_> = all.iter().filter(|(on, _)| *on).collect();
    let on: Vec<_> = on.into_iter().map(|(_, text)| *text).collect();
    on.join(",")
}

/// For example `local:iso/debian.iso`.
fn is_volume(volume: &str, folder: &str) -> bool {
    let Some((storage, path)) = volume.split_once(':') else {
        return false;
    };
    let name = path
        .strip_prefix(folder)
        .and_then(|path| path.strip_prefix('/'));
    let refused = |c: char| c.is_whitespace() || c.is_control() || matches!(c, ',' | '=' | '/');
    is_storage_name(storage) && name.is_some_and(|name| !name.is_empty() && !name.contains(refused))
}

/// The drives that a VM can have its disks on.
pub fn is_vm_disk(name: &str) -> bool {
    let kinds = ["scsi", "virtio", "sata", "ide"];
    kinds.iter().any(|kind| {
        let number = name.strip_prefix(kind);
        number.is_some_and(|number| {
            (1..=2).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit())
        })
    })
}

/// The lines that are not empty and not notes.
fn keys(text: &str) -> Vec<&str> {
    let lines = text.lines().map(str::trim);
    lines
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

/// Only public keys, one for each line.
fn check_keys(text: &str) -> Result<(), Wrong> {
    let is_key = |line: &&str| {
        let mut words = line.split_whitespace();
        let kind = words.next().unwrap_or_default();
        let known = kind.starts_with("ssh-") || kind.starts_with("ecdsa-sha2-") || {
            kind.starts_with("sk-ssh-") || kind.starts_with("sk-ecdsa-")
        };
        let base64 = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=');
        let body = words.next();
        known
            && body.is_some_and(|body| body.starts_with("AAAA") && body.chars().all(base64))
            && !line.contains(char::is_control)
    };
    ensure(keys(text).iter().all(is_key), Wrong::Keys)
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5 me@example";

    fn fixed(address: &str, gateway: Option<&str>) -> Address {
        Address::Static {
            address: address.into(),
            gateway: gateway.map(str::to_owned),
        }
    }

    fn container() -> NewContainer {
        NewContainer {
            vmid: 103,
            name: "web".into(),
            template: "local:vztmpl/debian-13.tar.zst".into(),
            password: "12345".to_owned().into(),
            storage: "local-lvm".into(),
            disk_gib: 8,
            memory: 512,
            swap: 256,
            net: Net {
                bridge: "vmbr0".into(),
                ..Net::default()
            },
            ..NewContainer::default()
        }
    }

    fn vm() -> NewVm {
        NewVm {
            vmid: 104,
            name: "desk".into(),
            storage: "local-lvm".into(),
            disk_gib: 32,
            cores: 2,
            memory: 2048,
            bridge: "vmbr0".into(),
            ..NewVm::default()
        }
    }

    fn clone() -> NewClone {
        NewClone {
            vmid: 105,
            name: "copy".into(),
            template: 900,
            ..NewClone::default()
        }
    }

    fn lines(options: &Options) -> Vec<String> {
        let lines = options.iter();
        lines
            .map(|(name, value)| format!("{name}={value}"))
            .collect()
    }

    #[test]
    fn container_options() {
        let few = container();
        assert_eq!(few.check(), Ok(()));
        assert_eq!(
            lines(&few.options()),
            [
                "vmid=103",
                "hostname=web",
                "ostemplate=local:vztmpl/debian-13.tar.zst",
                "password=12345",
                "rootfs=local-lvm:8",
                "memory=512",
                "swap=256",
                "net0=name=eth0,bridge=vmbr0,firewall=1",
                "onboot=0",
                "unprivileged=1",
                "start=0",
            ]
        );
        let all = NewContainer {
            password: Secret::default(),
            ssh_keys: format!("# mine\n\n  {KEY}  \n{KEY}\n"),
            cores: Some(2),
            net: Net {
                bridge: "vmbr0".into(),
                vlan: Some(20),
                v4: fixed("192.0.2.21/24", Some("192.0.2.1")),
                v6: Address::Auto,
            },
            start_at_boot: true,
            nesting: true,
            start: true,
            privileged: true,
            devices: vec!["/dev/dri/renderD128".into(), "/dev/ttyUSB0".into()],
            features: vec![Feature::Fuse],
            ..few
        };
        assert_eq!(all.check(), Ok(()));
        let keys = format!("ssh-public-keys={KEY}\n{KEY}");
        let card = "net0=name=eth0,bridge=vmbr0,firewall=1,tag=20,\
                    ip=192.0.2.21/24,gw=192.0.2.1,ip6=auto";
        assert_eq!(
            lines(&all.options()),
            [
                "vmid=103",
                "hostname=web",
                "ostemplate=local:vztmpl/debian-13.tar.zst",
                keys.as_str(),
                "rootfs=local-lvm:8",
                "cores=2",
                "memory=512",
                "swap=256",
                card,
                "onboot=1",
                "unprivileged=0",
                "features=nesting=1,fuse=1",
                "dev0=/dev/dri/renderD128",
                "dev1=/dev/ttyUSB0",
                "start=1",
            ]
        );
    }

    #[test]
    fn vm_options() {
        let few = vm();
        assert_eq!(few.check(), Ok(()));
        assert_eq!(
            lines(&few.options()),
            [
                "vmid=104",
                "name=desk",
                "ostype=l26",
                "cpu=x86-64-v2-AES",
                "sockets=1",
                "cores=2",
                "memory=2048",
                "scsihw=virtio-scsi-single",
                "scsi0=local-lvm:32,iothread=1",
                "boot=order=scsi0",
                "net0=virtio,bridge=vmbr0,firewall=1",
                "agent=1",
                "onboot=0",
                "start=0",
            ]
        );
        let all = NewVm {
            iso: Some("local:iso/debian.iso".into()),
            os: Os::Other,
            vlan: Some(5),
            uefi: true,
            ..few
        };
        assert_eq!(all.check(), Ok(()));
        let lines = lines(&all.options());
        for expected in [
            "ostype=other",
            "ide2=local:iso/debian.iso,media=cdrom",
            "boot=order=scsi0;ide2",
            "net0=virtio,bridge=vmbr0,firewall=1,tag=5",
            "bios=ovmf",
            "machine=q35",
            "efidisk0=local-lvm:1,efitype=4m,pre-enrolled-keys=1",
        ] {
            assert!(lines.iter().any(|line| line == expected), "{expected}");
        }
    }

    #[test]
    fn clone_options() {
        let few = clone();
        assert_eq!(few.check(), Ok(()));
        assert_eq!(lines(&few.clone_options()), ["newid=105", "name=copy"]);
        assert_eq!(lines(&few.settings()), ["onboot=0"]);
        let all = NewClone {
            full: Some("local-lvm".into()),
            cores: Some(4),
            memory: Some(4096),
            cloud: Some(Cloud {
                user: "admin".into(),
                ssh_keys: KEY.into(),
                v4: Address::Dhcp,
                v6: fixed("2001:db8::2/64", None),
            }),
            start_at_boot: true,
            ..few
        };
        assert_eq!(all.check(), Ok(()));
        let copy = ["newid=105", "name=copy", "full=1", "storage=local-lvm"];
        assert_eq!(lines(&all.clone_options()), copy);
        assert_eq!(
            lines(&all.settings()),
            [
                "cores=4",
                "memory=4096",
                "onboot=1",
                "ciuser=admin",
                "sshkeys=ssh-ed25519%20AAAAC3NzaC1lZDI1NTE5%20me%40example",
                "ipconfig0=ip=dhcp,ip6=2001:db8::2/64",
            ]
        );
    }

    #[test]
    fn container_needs_a_way_in() {
        let mut new = container();
        new.password = Secret::default();
        assert_eq!(new.check(), Err(Wrong::NoWayIn));
        new.ssh_keys = "# only a note".into();
        assert_eq!(new.check(), Err(Wrong::NoWayIn));
        new.ssh_keys = KEY.into();
        assert_eq!(new.check(), Ok(()));
        new.password = "1234".to_owned().into();
        assert_eq!(new.check(), Err(Wrong::Password));
    }

    #[test]
    fn only_root_for_devices_and_features() {
        let with = |change: fn(&mut NewContainer)| {
            let mut new = container();
            change(&mut new);
            new.needs_root()
        };
        assert!(!with(|_| {}));
        assert!(!with(|new| new.nesting = true));
        assert!(with(|new| new.privileged = true));
        assert!(with(|new| new.features = vec![Feature::Keyctl]));
        assert!(with(|new| new.devices = vec!["/dev/fuse".into()]));
    }

    #[test]
    fn values_cannot_add_options() {
        let with = |change: &dyn Fn(&mut NewContainer)| {
            let mut new = container();
            change(&mut new);
            new.check().unwrap_err()
        };
        for bad in ["a,b", "a=b", "a\nb", "a b", ""] {
            assert_eq!(with(&|new| new.name = bad.into()), Wrong::Name);
            assert_eq!(with(&|new| new.storage = bad.into()), Wrong::Storage);
            assert_eq!(with(&|new| new.net.bridge = bad.into()), Wrong::Bridge);
            let volume = format!("local:vztmpl/{bad}");
            assert_eq!(with(&|new| new.template = volume.clone()), Wrong::Template);
            let device = format!("/dev/{bad}");
            assert_eq!(
                with(&|new| new.devices = vec![device.clone()]),
                Wrong::Device
            );
        }
        for bad in [
            "192.0.2.1",
            "192.0.2.1/33",
            "192.0.2.1/+8",
            "a/8",
            "2001:db8::1/64",
        ] {
            let error = with(&|new| new.net.v4 = fixed(bad, None));
            assert_eq!(error, Wrong::Address, "{bad}");
        }
        let error = with(&|new| new.net.v4 = fixed("192.0.2.2/24", Some("a,tag=1")));
        assert_eq!(error, Wrong::Gateway);
        assert_eq!(with(&|new| new.net.v4 = Address::Auto), Wrong::Address);
        assert_eq!(with(&|new| new.net.vlan = Some(4095)), Wrong::Vlan);
        assert_eq!(with(&|new| new.vmid = 99), Wrong::Id);
        let mut copy = clone();
        let disk = |disk: &str| {
            Some(Grow {
                disk: disk.into(),
                gib: 1,
            })
        };
        copy.grow = disk("scsi0");
        assert_eq!(copy.check(), Ok(()));
        copy.grow = disk("efidisk0");
        assert_eq!(copy.check(), Err(Wrong::Disk));
    }

    #[test]
    fn only_public_keys() {
        assert_eq!(check_keys(KEY), Ok(()));
        for bad in [
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "ssh-ed25519",
            "ssh-ed25519 secret",
            "hello",
        ] {
            assert_eq!(check_keys(bad), Err(Wrong::Keys), "{bad}");
        }
    }

    #[test]
    fn device_is_under_dev() {
        let check = |device: &str| check_devices(&[device.to_owned()]);
        assert_eq!(check("/dev/dri/renderD128"), Ok(()));
        assert_eq!(check("/dev/serial/by-id/usb-A_1.0-if00"), Ok(()));
        for bad in ["/dev/../etc", "/etc/passwd", "/dev/", "/dev/a/./b", "dev/a"] {
            assert_eq!(check(bad), Err(Wrong::Device), "{bad}");
        }
        let twice = ["/dev/fuse".to_owned(), "/dev/fuse".to_owned()];
        assert_eq!(check_devices(&twice), Err(Wrong::Device));
    }

    #[test]
    fn some_features_need_an_unprivileged_container() {
        let mut new = container();
        new.privileged = true;
        new.features = vec![Feature::Keyctl];
        assert_eq!(new.check(), Err(Wrong::Features));
        new.features = vec![Feature::Fuse];
        assert_eq!(new.check(), Ok(()));
    }

    #[test]
    fn secret_is_never_written() {
        let mut new = container();
        new.password = "very-secret".to_owned().into();
        let text = format!("{new:?}");
        assert!(text.contains("web") && !text.contains("very-secret"));
    }
}
