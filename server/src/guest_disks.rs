//! The disks of a guest: what the page shows, and the options of new ones.

use std::fmt::Write;

use serde::{Deserialize, Serialize};

use crate::create::{Wrong, is_vm_disk};
use crate::pve::{GuestConfig, GuestKind, is_storage_name};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DiskView {
    /// The option of Proxmox, for example `scsi0`.
    pub name: String,
    /// Empty when it is not on a storage, such as a folder of the node.
    pub storage: String,
    pub gib: Option<f64>,
    /// Its folder inside a container.
    pub mount: Option<String>,
    pub can_grow: bool,
    /// As Proxmox writes it.
    pub value: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct NewDisk {
    pub storage: String,
    pub gib: u32,
    /// Only for containers.
    #[serde(default)]
    pub mount: Option<String>,
    pub backup: bool,
}

/// How many disks fit on each kind of drive of a VM.
const DRIVES: [(&str, usize); 4] = [("scsi", 31), ("virtio", 16), ("sata", 6), ("ide", 4)];
const MOUNT_POINTS: usize = 256;

pub fn disks(config: &GuestConfig) -> Vec<DiskView> {
    let others = ["rootfs", "mp", "efidisk", "tpmstate", "unused"];
    let is_disk = |name: &str| {
        let kind = kind(name);
        let known = others.contains(&kind) || DRIVES.iter().any(|(drive, _)| *drive == kind);
        known && (kind.len() < name.len() || kind == "rootfs")
    };
    let options = config.values.iter().filter(|(name, _)| is_disk(name));
    options.map(|(name, value)| view(name, value)).collect()
}

fn view(name: &str, value: &str) -> DiskView {
    let volume = value.split(',').next().unwrap_or_default();
    let volume = volume.strip_prefix("volume=").unwrap_or(volume);
    let volume = volume.strip_prefix("file=").unwrap_or(volume);
    let storage = match volume.split_once(':') {
        Some((storage, _)) if is_storage_name(storage) => storage,
        _ => "",
    };
    let real = !storage.is_empty() && option(value, "media") != Some("cdrom");
    let grows = matches!(kind(name), "rootfs" | "mp") || is_vm_disk(name);
    let mount = option(value, "mp").filter(|_| kind(name) == "mp");
    DiskView {
        name: name.to_owned(),
        storage: storage.to_owned(),
        gib: option(value, "size").and_then(gib),
        mount: mount.map(str::to_owned),
        can_grow: real && grows,
        value: value.to_owned(),
    }
}

/// For example `scsi` for `scsi0`.
fn kind(name: &str) -> &str {
    name.trim_end_matches(|c: char| c.is_ascii_digit())
}

fn option<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    let mut options = value.split(',').filter_map(|part| part.split_once('='));
    options
        .find(|(found, _)| *found == name)
        .map(|(_, value)| value)
}

/// Reads sizes such as `8G` and `512M`. Without a letter they are bytes.
fn gib(size: &str) -> Option<f64> {
    let digits = size.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let power = match &size[digits.len()..] {
        "" => -3,
        "K" => -2,
        "M" => -1,
        "G" => 0,
        "T" => 1,
        _ => return None,
    };
    let number: f64 = digits.parse().ok()?;
    Some(number * 1024_f64.powi(power))
}

/// The option of the next disk. A VM gets the kind of drive that it already uses, because
/// the system inside may not have a driver for the others. `taken` are the options that wait
/// for a restart.
pub fn free_name(kind: GuestKind, config: &GuestConfig, taken: &[String]) -> Option<String> {
    let free = |drive: &str, most: usize| {
        let mut names = (0..most).map(|number| format!("{drive}{number}"));
        names.find(|name| !config.values.contains_key(name) && !taken.contains(name))
    };
    if kind == GuestKind::Container {
        return free("mp", MOUNT_POINTS);
    }
    let all = disks(config);
    let used = |drive: &&(&str, usize)| {
        all.iter()
            .any(|disk| disk.can_grow && self::kind(&disk.name) == drive.0)
    };
    let own = DRIVES.iter().find(used);
    let own = own.and_then(|(drive, most)| free(drive, *most));
    own.or_else(|| free(DRIVES[0].0, DRIVES[0].1))
}

/// Only what differs from the defaults of Proxmox is said: the disks of a VM are in the
/// backups, and the mount points of a container are not.
pub fn new_disk(
    kind: GuestKind,
    storage: &str,
    gib: u32,
    mount: Option<&str>,
    backup: bool,
) -> Result<String, Wrong> {
    if !is_storage_name(storage) {
        return Err(Wrong::Storage);
    }
    if gib == 0 {
        return Err(Wrong::Disk);
    }
    let mut value = format!("{storage}:{gib}");
    match kind {
        GuestKind::Container => {
            let mount = mount.filter(|path| is_folder(path)).ok_or(Wrong::Mount)?;
            let _ = write!(value, ",mp={mount}");
            if backup {
                value.push_str(",backup=1");
            }
        }
        GuestKind::Vm if !backup => value.push_str(",backup=0"),
        GuestKind::Vm => {}
    }
    Ok(value)
}

/// A whole path that stays where it says. A comma would add options to the disk.
fn is_folder(path: &str) -> bool {
    let plain = |c: char| !c.is_control() && c != ',';
    let part = |part: &str| !matches!(part, "" | "." | "..");
    path.strip_prefix('/')
        .is_some_and(|path| path.split('/').all(part) && path.chars().all(plain))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pve::GuestConfig;

    fn config(values: &[(&str, &str)]) -> GuestConfig {
        let values = values.iter();
        GuestConfig {
            digest: "1".into(),
            values: values
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    fn named(values: &[(&str, &str)], taken: &[&str], kind: GuestKind) -> String {
        let taken: Vec<_> = taken.iter().map(|name| (*name).to_owned()).collect();
        free_name(kind, &config(values), &taken).unwrap()
    }

    #[test]
    fn disks_are_listed() {
        let all = config(&[
            ("rootfs", "local-lvm:vm-102-disk-0,size=8G"),
            ("mp0", "/srv/x,mp=/x,size=1G"),
            ("mp1", "volume=tank:subvol-1,mp=/data,size=1T"),
            ("scsihw", "x"),
            ("scsi1", "x"),
            ("ide", "x"),
            ("ostype", "l26"),
        ]);
        let all = disks(&all);
        let names: Vec<_> = all.iter().map(|disk| disk.name.as_str()).collect();
        assert_eq!(names, ["mp0", "mp1", "rootfs", "scsi1"]);
        // A folder of the node is not a disk that can grow.
        assert_eq!((all[0].storage.as_str(), all[0].can_grow), ("", false));
        assert_eq!((all[1].storage.as_str(), all[1].can_grow), ("tank", true));
        assert_eq!(all[1].mount.as_deref(), Some("/data"));
        assert_eq!((all[2].gib, &all[2].mount), (Some(8.0), &None));
    }

    #[test]
    fn disk_sizes_are_read() {
        let sizes = ["8G", "512M", "1T", "4194304K", "1073741824"].map(gib);
        assert_eq!(sizes, [8.0, 0.5, 1024.0, 4.0, 1.0].map(Some));
        assert_eq!([gib(""), gib("G"), gib("8X"), gib("é")], [None; 4]);
    }

    #[test]
    fn cdrom_and_cloud_init_do_not_grow() {
        let all = config(&[
            ("ide0", "none,media=cdrom"),
            ("ide1", "local:iso/debian.iso,media=cdrom,size=600M"),
            ("ide2", "local-lvm:vm-900-cloudinit,media=cdrom,size=4M"),
            ("efidisk0", "local-lvm:vm-900-disk-1,size=4M"),
            ("tpmstate0", "local-lvm:vm-900-disk-2,size=4M"),
            ("unused0", "local-lvm:vm-900-disk-3"),
            ("virtio0", "/dev/disk/by-id/x,size=1G"),
        ]);
        assert!(disks(&all).iter().all(|disk| !disk.can_grow));
        assert!(disks(&config(&[("scsi0", "local-lvm:vm-900-disk-0,size=4M")]))[0].can_grow);
    }

    #[test]
    fn free_name_counts_pending_and_unused() {
        let (container, vm) = (GuestKind::Container, GuestKind::Vm);
        let one = [("mp0", "a:1"), ("unused0", "a:2")];
        assert_eq!(named(&one, &[], container), "mp1");
        assert_eq!(named(&one, &["mp1", "memory"], container), "mp2");
        let one = [("scsi0", "a:x"), ("unused1", "a:2")];
        assert_eq!(named(&one, &[], vm), "scsi1");
        assert_eq!(named(&[], &[], vm), "scsi0");
        // The system inside surely reads the kind it starts from.
        let sata = [("sata0", "a:x"), ("ide2", "none,media=cdrom")];
        assert_eq!(named(&sata, &[], vm), "sata1");
        let full = ["ide0", "ide1", "ide2", "ide3"].map(|name| (name, "a:x"));
        assert_eq!(named(&full, &[], vm), "scsi0");
    }

    #[test]
    fn backups_start_as_in_proxmox() {
        let container =
            |backup| new_disk(GuestKind::Container, "tank", 5, Some("/data"), backup).unwrap();
        assert_eq!(container(false), "tank:5,mp=/data");
        assert_eq!(container(true), "tank:5,mp=/data,backup=1");
        let vm = |backup| new_disk(GuestKind::Vm, "tank", 5, None, backup).unwrap();
        assert_eq!(
            (vm(true), vm(false)),
            ("tank:5".into(), "tank:5,backup=0".into())
        );
    }

    #[test]
    fn mount_stays_inside() {
        let mount = |path| new_disk(GuestKind::Container, "tank", 5, path, false);
        for path in [
            "/", "a", "/a/../b", "/a,ro=1", "/a/", "//a", "/./a", "", "/a\nb",
        ] {
            assert_eq!(mount(Some(path)), Err(Wrong::Mount), "{path:?}");
        }
        assert_eq!(mount(None), Err(Wrong::Mount));
        assert!(mount(Some("/srv/my data")).is_ok());
        let kind = GuestKind::Vm;
        assert_eq!(new_disk(kind, "a:b", 5, None, true), Err(Wrong::Storage));
        assert_eq!(new_disk(kind, "tank", 0, None, true), Err(Wrong::Disk));
    }
}
