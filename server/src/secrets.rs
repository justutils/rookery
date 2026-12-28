//! Encrypts the secrets stored in the database with a key kept in its own file.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;

#[derive(Clone)]
pub struct SecretBox {
    cipher: Arc<XChaCha20Poly1305>,
}

impl SecretBox {
    pub fn load_or_create(path: &Path) -> Result<SecretBox> {
        let key = match std::fs::read(path) {
            Ok(bytes) => <[u8; KEY_LEN]>::try_from(bytes)
                .map_err(|_| anyhow!("{} is not a valid key file", path.display()))?,
            Err(error) if error.kind() == ErrorKind::NotFound => create_key(path)?,
            Err(error) => {
                return Err(error).with_context(|| format!("cannot read {}", path.display()));
            }
        };
        Ok(SecretBox {
            cipher: Arc::new(XChaCha20Poly1305::new((&key).into())),
        })
    }

    /// `context` says what the secret is for. Opening it needs the same context,
    /// so an encrypted value cannot be moved from one record to another.
    pub fn seal(&self, context: &str, plain: &[u8]) -> Result<Vec<u8>> {
        let nonce: [u8; NONCE_LEN] = random()?;
        let payload = Payload {
            msg: plain,
            aad: context.as_bytes(),
        };
        let sealed = self
            .cipher
            .encrypt(&XNonce::from(nonce), payload)
            .map_err(|_| anyhow!("cannot encrypt a secret"))?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    pub fn open(&self, context: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        let Some((nonce, message)) = sealed.split_first_chunk::<NONCE_LEN>() else {
            bail!("an encrypted secret is damaged");
        };
        let payload = Payload {
            msg: message,
            aad: context.as_bytes(),
        };
        self.cipher
            .decrypt(&XNonce::from(*nonce), payload)
            .map_err(|_| anyhow!("cannot decrypt a secret: the key file does not match the data"))
    }
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|error| anyhow!("no random numbers: {error}"))?;
    Ok(bytes)
}

fn create_key(path: &Path) -> Result<[u8; KEY_LEN]> {
    let key = random()?;
    let write = || -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(&key)?;
        file.sync_all()?;
        if let Some(parent) = path.parent() {
            File::open(parent)?.sync_all()?;
        }
        Ok(())
    };
    write().with_context(|| format!("cannot create {}", path.display()))?;
    Ok(key)
}

/// A text that is never written anywhere, and that does not stay in memory after its use.
#[derive(Clone, Default, serde::Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for Secret {
    fn from(text: String) -> Secret {
        Secret(text)
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
        // Without this the compiler could leave out the line above.
        std::hint::black_box(&bytes);
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn secret_box() -> (tempfile::TempDir, SecretBox) {
        let dir = tempfile::tempdir().unwrap();
        let secrets = SecretBox::load_or_create(&dir.path().join("key")).unwrap();
        (dir, secrets)
    }

    #[test]
    fn secret_roundtrip() {
        let (dir, secrets) = secret_box();
        let sealed = secrets.seal("node:1", b"x").unwrap();
        let reloaded = SecretBox::load_or_create(&dir.path().join("key")).unwrap();
        assert_eq!(reloaded.open("node:1", &sealed).unwrap(), b"x");
    }

    #[test]
    fn secret_rejects_other_context() {
        let (_dir, secrets) = secret_box();
        let sealed = secrets.seal("node:1", b"x").unwrap();
        assert!(secrets.open("node:2", &sealed).is_err());
    }

    #[test]
    fn key_file_is_private() {
        let (dir, _secrets) = secret_box();
        let mode = std::fs::metadata(dir.path().join("key"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn damaged_key_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        std::fs::write(&path, b"short").unwrap();
        assert!(SecretBox::load_or_create(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"short");
    }
}
