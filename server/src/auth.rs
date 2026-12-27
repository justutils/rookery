//! The administrator's password, the sessions and the limit on attempts.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::{Context, Result, anyhow};
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::db::{Db, get_setting};
use crate::secrets::random;

pub const MIN_PASSWORD_CHARS: usize = 12;
const SESSION_SECONDS: i64 = 7 * 24 * 60 * 60;
/// A session in use is renewed at most this often, to avoid a write on every request.
const RENEW_SECONDS: i64 = 60 * 60;
const FREE_ATTEMPTS: u32 = 5;
const FIRST_BLOCK_SECONDS: i64 = 30;
const LONGEST_BLOCK_SECONDS: i64 = 15 * 60;
const PASSWORD: &str = "admin_password";

pub struct Auth {
    /// Present only until a password exists.
    setup_code: Mutex<Option<String>>,
    attempts: Mutex<HashMap<IpAddr, Attempts>>,
    /// Each hash takes 19 MiB, so they are computed one at a time.
    hashing: Semaphore,
}

struct Attempts {
    failures: u32,
    last: i64,
    blocked_until: i64,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub token_hash: Vec<u8>,
    pub csrf: String,
    pub expires_at: i64,
}

impl Auth {
    pub async fn load(db: &Db) -> Result<Auth> {
        let configured = is_configured(db).await?;
        let setup_code = if configured {
            None
        } else {
            Some(hex::encode(random::<16>()?))
        };
        Ok(Auth {
            setup_code: Mutex::new(setup_code),
            attempts: Mutex::default(),
            hashing: Semaphore::new(1),
        })
    }

    pub fn setup_code(&self) -> Option<String> {
        lock(&self.setup_code).clone()
    }

    pub fn is_setup_code(&self, code: &str) -> bool {
        // Comparing digests tells nothing about how much of the code was right.
        lock(&self.setup_code)
            .as_ref()
            .is_some_and(|expected| sha256(expected) == sha256(&code.trim().to_lowercase()))
    }

    /// Saves the first password. Returns false when there is one already.
    pub async fn set_first_password(&self, db: &Db, password: String) -> Result<bool> {
        let hash = self
            .hash_task(move || {
                Ok(argon2()?
                    .hash_password(password.as_bytes())
                    .map_err(|error| anyhow!("cannot hash the password: {error}"))?
                    .to_string())
            })
            .await?;
        let saved = db
            .call(move |connection| {
                Ok(connection.execute(
                    "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
                    params![PASSWORD, hash.as_bytes()],
                )?)
            })
            .await?;
        if saved == 1 {
            *lock(&self.setup_code) = None;
        }
        Ok(saved == 1)
    }

    pub async fn is_password(&self, db: &Db, password: String) -> Result<bool> {
        let Some(hash) = db.call(|c| get_setting(c, PASSWORD)).await? else {
            return Ok(false);
        };
        self.hash_task(move || {
            let hash = String::from_utf8(hash)?;
            let hash = PasswordHash::new(&hash)
                .map_err(|error| anyhow!("the saved password is damaged: {error}"))?;
            Ok(argon2()?
                .verify_password(password.as_bytes(), &hash)
                .is_ok())
        })
        .await
    }

    async fn hash_task<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let _permit = self.hashing.acquire().await?;
        tokio::task::spawn_blocking(work)
            .await
            .context("a password task failed")?
    }

    /// Counts an attempt as failed until `attempt_succeeded`, so parallel requests
    /// cannot get past the limit. Returns the seconds to wait when it is blocked.
    pub fn begin_attempt(&self, address: IpAddr, now: i64) -> Result<(), i64> {
        let mut attempts = lock(&self.attempts);
        attempts.retain(|_, entry| (now - entry.last).abs() < 2 * LONGEST_BLOCK_SECONDS);
        let entry = attempts.entry(client(address)).or_insert(Attempts {
            failures: 0,
            last: now,
            blocked_until: now,
        });
        // If the clock went back, the wait must not grow.
        let wait = (entry.blocked_until - now).min(LONGEST_BLOCK_SECONDS);
        if wait > 0 {
            return Err(wait);
        }
        entry.failures += 1;
        entry.last = now;
        if let Some(extra) = entry.failures.checked_sub(FREE_ATTEMPTS) {
            let block = FIRST_BLOCK_SECONDS << extra.min(5);
            entry.blocked_until = now + block.min(LONGEST_BLOCK_SECONDS);
        }
        Ok(())
    }

    pub fn attempt_succeeded(&self, address: IpAddr) {
        lock(&self.attempts).remove(&client(address));
    }
}

/// An IPv6 client usually owns a whole /64 network.
fn client(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6((v6.to_bits() >> 64 << 64).into()),
        v4 => v4,
    }
}

pub async fn is_configured(db: &Db) -> Result<bool> {
    db.call(|c| Ok(get_setting(c, PASSWORD)?.is_some())).await
}

/// Opens a session and returns the token for the cookie. Only its hash is stored.
pub async fn open_session(db: &Db, now: i64) -> Result<String> {
    let token = hex::encode(random::<32>()?);
    let csrf = hex::encode(random::<32>()?);
    let token_hash = sha256(&token);
    db.call(move |connection| {
        connection.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
        connection.execute(
            "INSERT INTO sessions (token_hash, csrf, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![token_hash, csrf, now, now + SESSION_SECONDS],
        )?;
        Ok(())
    })
    .await?;
    Ok(token)
}

/// Finds a valid session and renews it.
pub async fn find_session(db: &Db, token: &str, now: i64) -> Result<Option<Session>> {
    let token_hash = sha256(token);
    db.call(move |connection| {
        let session = connection
            .query_row(
                "SELECT csrf, expires_at FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
                params![token_hash, now],
                |row| {
                    Ok(Session {
                        token_hash: token_hash.clone(),
                        csrf: row.get(0)?,
                        expires_at: row.get(1)?,
                    })
                },
            )
            .optional()?;
        let Some(mut session) = session else {
            return Ok(None);
        };
        let renewed = now + SESSION_SECONDS;
        if renewed - session.expires_at >= RENEW_SECONDS {
            connection.execute(
                "UPDATE sessions SET expires_at = ?1 WHERE token_hash = ?2",
                params![renewed, token_hash],
            )?;
            session.expires_at = renewed;
        }
        Ok(Some(session))
    })
    .await
}

/// Checks a session without renewing it.
pub async fn is_open(db: &Db, token_hash: Vec<u8>, now: i64) -> Result<bool> {
    db.call(move |connection| {
        Ok(connection
            .prepare("SELECT 1 FROM sessions WHERE token_hash = ?1 AND expires_at > ?2")?
            .exists(params![token_hash, now])?)
    })
    .await
}

pub async fn close_session(db: &Db, token_hash: Vec<u8>) -> Result<()> {
    db.call(move |connection| {
        connection.execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash])?;
        Ok(())
    })
    .await
}

/// Removes the password and every session. The next start prints a new setup code.
pub async fn reset_password(db: &Db) -> Result<()> {
    db.call(|connection| {
        let transaction = connection.transaction()?;
        transaction.execute("DELETE FROM settings WHERE key = ?1", [PASSWORD])?;
        transaction.execute("DELETE FROM sessions", [])?;
        transaction.commit()?;
        Ok(())
    })
    .await
}

fn argon2() -> Result<Argon2<'static>> {
    let params = Params::new(19_456, 2, 1, None)
        .map_err(|error| anyhow!("wrong password parameters: {error}"))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn sha256(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> Auth {
        Auth {
            setup_code: Mutex::default(),
            attempts: Mutex::default(),
            hashing: Semaphore::new(1),
        }
    }

    #[test]
    fn block_grows_to_fifteen_minutes() {
        let auth = auth();
        let address: IpAddr = "192.0.2.1".parse().unwrap();
        let mut now = 0;
        for _ in 0..5 {
            auth.begin_attempt(address, now).unwrap();
        }
        let mut waits = Vec::new();
        for _ in 0..7 {
            let wait = auth.begin_attempt(address, now).unwrap_err();
            waits.push(wait);
            now += wait;
            auth.begin_attempt(address, now).unwrap();
        }
        assert_eq!(waits, [30, 60, 120, 240, 480, 900, 900]);
    }

    #[test]
    fn other_addresses_are_not_blocked() {
        let auth = auth();
        for _ in 0..5 {
            auth.begin_attempt("2001:db8::1".parse().unwrap(), 0)
                .unwrap();
        }
        assert!(
            auth.begin_attempt("2001:db8::2".parse().unwrap(), 0)
                .is_err()
        );
        assert!(
            auth.begin_attempt("2001:db8:0:1::1".parse().unwrap(), 0)
                .is_ok()
        );
    }
}
