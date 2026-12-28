//! The login of `root@pam` on a node, for what Proxmox refuses to every token.
//!
//! The password and the code live only during the request that brings them. The ticket lives
//! in the client that comes out of here, which is dropped once Proxmox has answered.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use serde::Deserialize;
use tokio::sync::Mutex as AsyncMutex;

use crate::AppState;
use crate::pve::{Login, PveClient, PveError};
use crate::secrets::Secret;

const USER: &str = "root@pam";
const FREE_FAILURES: u32 = 3;
const FIRST_WAIT: i64 = 30;
const LONGEST_WAIT: i64 = 15 * 60;
/// Proxmox blocks the codes of a user after 8 wrong ones in a row.
const MOST_WRONG_CODES: u32 = 5;

#[derive(Clone, Debug, Deserialize)]
pub struct Proof {
    pub password: Secret,
    #[serde(default)]
    pub code: Option<Secret>,
    /// The user has just logged in to Proxmox with a code, so its count starts again.
    #[serde(default)]
    pub codes_work: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum RootError {
    #[error("Only root@pam can do this: its password is needed")]
    PasswordNeeded,
    #[error("The password of root@pam is wrong")]
    WrongPassword,
    #[error("The one-time code of root@pam is needed")]
    CodeNeeded,
    #[error("The one-time code is wrong, or already used")]
    WrongCode,
    #[error("Too many wrong codes in a row. Log in to Proxmox with a code first")]
    CodesStopped,
    #[error("root@pam has no one-time codes, only other second factors")]
    OnlyHardwareKeys,
    #[error("Too many attempts. Wait {0} seconds")]
    Wait(i64),
}

/// The attempts on each node.
#[derive(Clone, Default)]
pub struct Roots {
    nodes: Arc<Mutex<HashMap<i64, Arc<AsyncMutex<Attempts>>>>>,
}

#[derive(Clone, Copy, Default)]
struct Attempts {
    failures: u32,
    /// Wrong codes in a row. Waiting does not clear them, as in Proxmox.
    codes: u32,
    blocked_until: i64,
}

impl Attempts {
    fn check(&self, now: i64) -> Result<(), RootError> {
        // After a change of the clock the wait is never longer than it can be.
        let wait = (self.blocked_until - now).min(LONGEST_WAIT);
        if wait > 0 {
            return Err(RootError::Wait(wait));
        }
        Ok(())
    }

    fn fail(&mut self, now: i64) {
        self.failures = self.failures.saturating_add(1);
        if let Some(extra) = self.failures.checked_sub(FREE_FAILURES) {
            let wait = FIRST_WAIT << extra.min(10);
            self.blocked_until = now + wait.min(LONGEST_WAIT);
        }
    }
}

impl Roots {
    /// Logs in with the proof. Attempts on one node go one at a time.
    pub async fn enter(
        &self,
        state: &AppState,
        node_id: i64,
        proof: Proof,
    ) -> anyhow::Result<PveClient> {
        let attempts = {
            let mut nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
            nodes.entry(node_id).or_default().clone()
        };
        let mut attempts = attempts.lock().await;
        let now = state.clock.now();
        attempts.check(now)?;
        if proof.codes_work {
            attempts.codes = 0;
        }
        if attempts.codes >= MOST_WRONG_CODES {
            return Err(RootError::CodesStopped.into());
        }
        let client = state.nodes.client(node_id).await?;
        // It counts as failed until the end, even if this never gets there.
        let before = *attempts;
        attempts.fail(now);
        let result = log_in(&client, &proof, &mut attempts.codes).await;
        match &result {
            Ok(_) => *attempts = Attempts::default(),
            Err(error) => {
                let wrong = matches!(
                    error.downcast_ref(),
                    Some(RootError::WrongPassword | RootError::WrongCode)
                );
                if !wrong {
                    // A code without an answer may have been counted by Proxmox.
                    let codes = attempts.codes;
                    *attempts = Attempts { codes, ..before };
                }
            }
        }
        result
    }

    pub fn remove_node(&self, node_id: i64) {
        let mut nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
        nodes.remove(&node_id);
    }
}

/// `codes` goes up before a code is sent.
async fn log_in(client: &PveClient, proof: &Proof, codes: &mut u32) -> anyhow::Result<PveClient> {
    let refused = |error: PveError, wrong: RootError| match error {
        PveError::Unauthorized => anyhow::Error::from(wrong),
        error => error.into(),
    };
    let first = client.log_in(USER, proof.password.as_str(), None).await;
    let first = first.map_err(|error| refused(error, RootError::WrongPassword))?;
    let Some(factors) = &first.factors else {
        return Ok(client.with_ticket(&first)?);
    };
    if !factors.totp {
        return Err(RootError::OnlyHardwareKeys.into());
    }
    let code = proof.code.as_ref().map(|code| code.as_str().trim());
    let Some(code) = code.filter(|code| !code.is_empty()) else {
        return Err(RootError::CodeNeeded.into());
    };
    let answer = Secret::from(format!("totp:{code}"));
    let challenge = Some(&first.ticket);
    *codes += 1;
    let second = client.log_in(USER, answer.as_str(), challenge).await;
    let second: Login = second.map_err(|error| refused(error, RootError::WrongCode))?;
    if second.factors.is_some() {
        return Err(RootError::WrongCode.into());
    }
    Ok(client.with_ticket(&second)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_double_up_to_a_limit() {
        let mut attempts = Attempts::default();
        let mut waits = Vec::new();
        for _ in 0..12 {
            attempts.fail(0);
            waits.push(attempts.blocked_until);
        }
        let expected = [0, 0, 30, 60, 120, 240, 480, 900, 900, 900, 900, 900];
        assert_eq!(waits, expected);
        assert!(attempts.check(900).is_ok());
        assert!(matches!(attempts.check(899), Err(RootError::Wait(1))));
        // The clock went back a day.
        assert!(matches!(attempts.check(-86_400), Err(RootError::Wait(900))));
    }
}
