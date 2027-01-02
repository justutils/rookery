//! The configuration file.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::de::Error;
use serde::{Deserialize, Deserializer};

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    /// Where the API answers alone, for the clients of Proxmox.
    pub api_listen: ApiListen,
    pub data_dir: PathBuf,
    /// PEM files of a certificate to use in place of the generated one.
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    // The rest is not in the file: only the tests change it.
    #[serde(skip)]
    pub wake_port: u16,
    #[serde(skip)]
    pub timing: Timing,
}

/// In the file it is an address or "off".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ApiListen {
    /// On the port of Proxmox, at the address of the pages.
    #[default]
    Usual,
    At(SocketAddr),
    Off,
}

/// The port that the clients of Proxmox try first.
const API_PORT: u16 = 8006;

impl<'de> Deserialize<'de> for ApiListen {
    fn deserialize<D: Deserializer<'de>>(input: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(input)?;
        if text == "off" {
            return Ok(ApiListen::Off);
        }
        let address = text.parse().map(ApiListen::At);
        address.map_err(|_| D::Error::custom("use an address with a port, or \"off\""))
    }
}

#[derive(Clone, Debug)]
pub struct Timing {
    pub poll: Duration,
    /// How often storage, network and permissions are read.
    pub slow: Duration,
    /// How often the pending updates are read.
    pub updates: Duration,
    /// How often the addresses of the guests are read.
    pub addresses: Duration,
    /// How often the last values are written while a node is on.
    pub save: Duration,
    /// How often a running action is looked at.
    pub follow: Duration,
    /// How often an open page is checked and kept connected.
    pub keep_alive: Duration,
    /// How long a wrong API token waits for its answer.
    pub wrong_token: Duration,
    /// How long the shell of a node can take to be ready.
    pub shell: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            poll: Duration::from_secs(10),
            slow: Duration::from_secs(60),
            updates: Duration::from_secs(3600),
            addresses: Duration::from_secs(300),
            save: Duration::from_secs(600),
            follow: Duration::from_secs(1),
            keep_alive: Duration::from_secs(20),
            wrong_token: Duration::from_secs(3),
            shell: Duration::from_secs(40),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            listen: SocketAddr::from((Ipv4Addr::UNSPECIFIED, 8443)),
            api_listen: ApiListen::default(),
            data_dir: PathBuf::from("/var/lib/rookery"),
            tls_cert: None,
            tls_key: None,
            wake_port: 9,
            timing: Timing::default(),
        }
    }
}

impl Config {
    /// The address of the API alone, if it has one.
    pub fn api_address(&self) -> Option<SocketAddr> {
        match self.api_listen {
            ApiListen::Usual => Some(SocketAddr::new(self.listen.ip(), API_PORT)),
            ApiListen::At(address) => Some(address),
            ApiListen::Off => None,
        }
    }

    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let config: Config =
            toml::from_str(&text).with_context(|| format!("{} is not valid", path.display()))?;
        if config.tls_cert.is_some() != config.tls_key.is_some() {
            bail!(
                "{}: set both tls_cert and tls_key, or neither",
                path.display()
            );
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> Result<Config> {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), text).unwrap();
        Config::load(file.path())
    }

    #[test]
    fn empty_file_gives_the_defaults() {
        let config = load("").unwrap();
        assert_eq!(config.listen.to_string(), "0.0.0.0:8443");
        assert_eq!(config.data_dir, Path::new("/var/lib/rookery"));
    }

    #[test]
    fn api_has_the_port_of_proxmox_unless_told_otherwise() {
        let address = |text: &str| {
            let address = load(text).unwrap().api_address();
            address.map(|address| address.to_string())
        };
        assert_eq!(address("").as_deref(), Some("0.0.0.0:8006"));
        // A console that is not open to the network does not open the API either.
        let local = address("listen = '127.0.0.1:8443'");
        assert_eq!(local.as_deref(), Some("127.0.0.1:8006"));
        let other = address("api_listen = '192.0.2.5:9000'");
        assert_eq!(other.as_deref(), Some("192.0.2.5:9000"));
        assert_eq!(address("api_listen = 'off'"), None);
        let error = load("api_listen = 'no'").unwrap_err();
        assert!(format!("{error:#}").contains("or \"off\""), "{error:#}");
    }

    #[test]
    fn unknown_setting_is_an_error() {
        assert!(load("lisen = '127.0.0.1:1'").is_err());
    }

    #[test]
    fn certificate_without_key_is_an_error() {
        assert!(load("tls_cert = '/tmp/cert.pem'").is_err());
    }
}
