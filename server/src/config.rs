//! The configuration file.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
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
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            listen: SocketAddr::from((Ipv4Addr::UNSPECIFIED, 8443)),
            data_dir: PathBuf::from("/var/lib/rookery"),
            tls_cert: None,
            tls_key: None,
            wake_port: 9,
            timing: Timing::default(),
        }
    }
}

impl Config {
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
    fn unknown_setting_is_an_error() {
        assert!(load("lisen = '127.0.0.1:1'").is_err());
    }

    #[test]
    fn certificate_without_key_is_an_error() {
        assert!(load("tls_cert = '/tmp/cert.pem'").is_err());
    }
}
