//! What only `root@pam` can change in a container: its devices, and features other than
//! nesting.

use serde::Serialize;

use crate::create::{Feature, Wrong, check_devices, check_features};
use crate::pve::GuestConfig;

const MOST_NUMBERS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hardware {
    pub privileged: bool,
    /// Their paths, for example `/dev/ttyUSB0`.
    pub devices: Vec<String>,
    pub features: Vec<Feature>,
}

pub fn hardware(config: &GuestConfig) -> Hardware {
    let value = config.values.get("features").map_or("", String::as_str);
    let on = |name: &str| {
        let mut parts = value.split(',').filter_map(|part| part.split_once('='));
        parts.any(|(found, value)| found == name && value == "1")
    };
    let all = [Feature::Keyctl, Feature::Fuse, Feature::Mknod];
    Hardware {
        privileged: config
            .values
            .get("unprivileged")
            .is_none_or(|one| one != "1"),
        devices: devices(config).map(|(_, path)| path.to_owned()).collect(),
        features: all.into_iter().filter(|one| on(name(*one))).collect(),
    }
}

fn name(feature: Feature) -> &'static str {
    match feature {
        Feature::Keyctl => "keyctl",
        Feature::Fuse => "fuse",
        Feature::Mknod => "mknod",
    }
}

/// The options and the paths, by number.
fn devices(config: &GuestConfig) -> impl Iterator<Item = (&str, &str)> {
    let mut all: Vec<_> = config
        .values
        .iter()
        .filter_map(|(name, value)| {
            let number: u32 = name.strip_prefix("dev")?.parse().ok()?;
            let path = value
                .split(',')
                .find_map(|part| match part.split_once('=') {
                    None => Some(part),
                    Some(("path", path)) => Some(path),
                    Some(_) => None,
                })?;
            Some((number, name.as_str(), path))
        })
        .collect();
    all.sort_by_key(|(number, ..)| *number);
    all.into_iter().map(|(_, name, path)| (name, path))
}

/// The new values, and the options to delete.
pub type Changes = (Vec<(String, String)>, Vec<String>);

/// What to send to Proxmox. A device that stays
/// keeps its owner and its rights, and features that Rookery does not know stay too.
/// `taken` are the options that wait for a restart.
pub fn changes(
    config: &GuestConfig,
    taken: &[String],
    wanted: &[String],
    features: &[Feature],
) -> Result<Changes, Wrong> {
    let before = hardware(config);
    let (mut set, mut delete) = (Vec::new(), Vec::new());
    if wanted != before.devices {
        let new: Vec<_> = wanted
            .iter()
            .filter(|path| !before.devices.contains(path))
            .cloned()
            .collect();
        // Proxmox may hold old ones that these rules would refuse.
        check_devices(&new)?;
        let gone = devices(config).filter(|(_, path)| !wanted.iter().any(|one| one == path));
        delete.extend(gone.map(|(name, _)| name.to_owned()));
        let mut free = (0..MOST_NUMBERS).map(|number| format!("dev{number}"));
        let mut free = free
            .by_ref()
            .filter(|name| !config.values.contains_key(name) && !taken.contains(name));
        for path in new {
            set.push((free.next().ok_or(Wrong::Device)?, path));
        }
    }
    let same =
        |one: &[Feature], other: &[Feature]| other.iter().all(|feature| one.contains(feature));
    if !same(features, &before.features) || !same(&before.features, features) {
        check_features(before.privileged, features)?;
        let value = config.values.get("features").map_or("", String::as_str);
        let known = [Feature::Keyctl, Feature::Fuse, Feature::Mknod];
        let own = |part: &&str| {
            let found = part.split_once('=').map_or(*part, |(found, _)| found);
            !found.is_empty() && known.iter().all(|feature| name(*feature) != found)
        };
        let mut parts: Vec<_> = value.split(',').filter(own).map(str::to_owned).collect();
        let on = known.iter().filter(|feature| features.contains(feature));
        parts.extend(on.map(|feature| format!("{}=1", name(*feature))));
        if parts.is_empty() {
            delete.push("features".to_owned());
        } else {
            set.push(("features".to_owned(), parts.join(",")));
        }
    }
    Ok((set, delete))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(values: &[(&str, &str)]) -> GuestConfig {
        let values = values.iter();
        GuestConfig {
            digest: "1".into(),
            values: values
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    fn texts(list: &[&str]) -> Vec<String> {
        list.iter().map(|one| (*one).to_owned()).collect()
    }

    #[test]
    fn hardware_is_read() {
        let found = hardware(&config(&[
            ("dev10", "path=/dev/net/tun"),
            ("dev2", "/dev/ttyUSB0,gid=20,mode=0660"),
            ("device", "x"),
            ("features", "nesting=1,keyctl=1,fuse=0"),
            ("unprivileged", "1"),
        ]));
        assert!(!found.privileged);
        assert_eq!(found.devices, ["/dev/ttyUSB0", "/dev/net/tun"]);
        assert_eq!(found.features, [Feature::Keyctl]);
        assert!(hardware(&config(&[])).privileged);
    }

    #[test]
    fn devices_that_stay_keep_their_options() {
        let old = config(&[
            ("dev0", "/dev/ttyUSB0,gid=20"),
            ("dev1", "/dev/net/tun"),
            ("unprivileged", "1"),
        ]);
        let change = |wanted: &[&str]| changes(&old, &texts(&["dev2"]), &texts(wanted), &[]);
        assert_eq!(
            change(&["/dev/ttyUSB0", "/dev/net/tun"]),
            Ok((vec![], vec![]))
        );
        // The number of what goes away is not used again at once, and dev2 waits for a restart.
        let set = vec![("dev3".to_owned(), "/dev/dri/card0".to_owned())];
        let expected = (set, texts(&["dev1"]));
        assert_eq!(change(&["/dev/ttyUSB0", "/dev/dri/card0"]), Ok(expected));
        assert_eq!(change(&["/etc/passwd"]), Err(Wrong::Device));
    }

    #[test]
    fn other_features_stay() {
        let old = config(&[
            ("features", "nesting=1,mount=nfs,fuse=1"),
            ("unprivileged", "1"),
        ]);
        let change = |features: &[Feature]| changes(&old, &[], &[], features);
        assert_eq!(change(&[Feature::Fuse]), Ok((vec![], vec![])));
        let value = "nesting=1,mount=nfs,keyctl=1".to_owned();
        let expected = (vec![("features".to_owned(), value)], vec![]);
        assert_eq!(change(&[Feature::Keyctl]), Ok(expected));
        let only = config(&[("features", "fuse=1")]);
        assert_eq!(
            changes(&only, &[], &[], &[]),
            Ok((vec![], texts(&["features"])))
        );
        // Without a line about it, it is privileged.
        assert_eq!(
            changes(&only, &[], &[], &[Feature::Keyctl]),
            Err(Wrong::Features)
        );
    }
}
