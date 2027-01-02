//! The agents inside the guests. Each has its own key, and speaks only for its guest.

pub mod protocol;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::Result;
use rusqlite::params;
use sha2::{Digest, Sha256};
use tokio::net::{UdpSocket, lookup_host};

use self::protocol::Report;
use crate::db::Db;
use crate::guest_store::Guests;
use crate::guests::GuestView;
use crate::secrets::random;

/// How long a code can be used.
pub const CODE_SECONDS: i64 = 15 * 60;
/// Seconds between two looks at the configuration of a guest whose agent has other cards.
const LOOK_SECONDS: i64 = 60;

/// A guest: its node and its ID.
pub type Place = (i64, u32);

struct Code {
    hash: Vec<u8>,
    expires: i64,
    identity: i64,
}

struct Agent {
    /// Of the guest that joined. Another one with its ID has another.
    identity: i64,
    key_hash: Vec<u8>,
    looked_at: i64,
    /// The last one, and when it came.
    report: Option<(i64, Report)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unknown {
    /// No guest has this key any more.
    Key,
    /// Nobody can tell now whether the guest is still the same.
    Wait,
}

#[derive(Clone)]
pub struct Agents {
    db: Db,
    guests: Guests,
    /// Only in memory: after a restart the user asks for another one.
    codes: Arc<Mutex<HashMap<Place, Code>>>,
    agents: Arc<Mutex<HashMap<Place, Agent>>>,
}

impl Agents {
    pub async fn load(db: Db, guests: Guests) -> Result<Agents> {
        let rows = db.call(|connection| {
            let sql = "SELECT node_id, vmid, identity, key_hash, report FROM agents";
            let mut statement = connection.prepare(sql)?;
            let rows = statement.query_map([], |row| {
                let report: Option<String> = row.get(4)?;
                let agent = Agent {
                    // Another version may have written it in another way.
                    report: report.and_then(|text| serde_json::from_str(&text).ok()),
                    identity: row.get(2)?,
                    key_hash: row.get(3)?,
                    looked_at: 0,
                };
                Ok(((row.get(0)?, row.get(1)?), agent))
            })?;
            Ok(rows.collect::<Result<HashMap<_, _>, _>>()?)
        });
        Ok(Agents {
            agents: Arc::new(Mutex::new(rows.await?)),
            codes: Arc::default(),
            db,
            guests,
        })
    }

    /// A code for this guest, in place of the one before. `None` while nobody knows whether the
    /// guest is still the same.
    pub fn invite(&self, place: Place, now: i64) -> Result<Option<(String, i64)>> {
        let Some(identity) = self.guests.identity(place.0, place.1) else {
            return Ok(None);
        };
        let code = hex::encode(random::<16>()?);
        let expires = now + CODE_SECONDS;
        let entry = Code {
            hash: sha256(&code),
            expires,
            identity,
        };
        lock(&self.codes).insert(place, entry);
        Ok(Some((code, expires)))
    }

    /// The guest that this code is for. It can still be used after this.
    pub fn invited(&self, code: &str, now: i64) -> Option<Place> {
        let hash = sha256(code);
        let mut codes = lock(&self.codes);
        codes.retain(|_, code| code.expires > now);
        let found = codes.iter().find(|(_, code)| code.hash == hash);
        let (place, code) = found?;
        let same = self.guests.identity(place.0, place.1) == Some(code.identity);
        same.then_some(*place)
    }

    /// Uses the code. The key before, if any, ends.
    pub async fn join(&self, code: &str, now: i64) -> Result<Option<String>> {
        let hash = sha256(code);
        let used = {
            let mut codes = lock(&self.codes);
            let found = codes.iter().find(|(_, code)| code.hash == hash);
            let place = found.map(|(place, _)| *place);
            place.and_then(|place| Some((place, codes.remove(&place)?)))
        };
        let Some((place, code)) = used.filter(|(_, code)| code.expires > now) else {
            return Ok(None);
        };
        let key = hex::encode(random::<32>()?);
        let agent = Agent {
            identity: code.identity,
            key_hash: sha256(&key),
            looked_at: 0,
            report: None,
        };
        let (identity, key_hash) = (agent.identity, agent.key_hash.clone());
        let insert = self.db.call(move |connection| {
            let sql = "INSERT OR REPLACE INTO agents (node_id, vmid, identity, key_hash, joined_at)
                       VALUES (?1, ?2, ?3, ?4, ?5)";
            connection.execute(sql, params![place.0, place.1, identity, key_hash, now])?;
            Ok(())
        });
        insert.await?;
        lock(&self.agents).insert(place, agent);
        Ok(Some(key))
    }

    /// The guest that has this key.
    pub fn find(&self, key: &str) -> Result<Place, Unknown> {
        let hash = sha256(key);
        let agents = lock(&self.agents);
        let found = agents.iter().find(|(_, agent)| agent.key_hash == hash);
        let (place, agent) = found.ok_or(Unknown::Key)?;
        match self.guests.identity(place.0, place.1) {
            None => Err(Unknown::Wait),
            Some(identity) if identity == agent.identity => Ok(*place),
            Some(_) => Err(Unknown::Key),
        }
    }

    /// What the agent of this guest found last, and when.
    pub fn report(&self, place: Place) -> Option<(i64, Report)> {
        lock(&self.agents).get(&place)?.report.clone()
    }

    pub async fn set_report(&self, place: Place, report: Report, now: i64) -> Result<()> {
        let report = (now, report);
        let text = serde_json::to_string(&report)?;
        let update = self.db.call(move |connection| {
            let sql = "UPDATE agents SET report = ?3 WHERE node_id = ?1 AND vmid = ?2";
            connection.execute(sql, params![place.0, place.1, text])?;
            Ok(())
        });
        update.await?;
        if let Some(agent) = lock(&self.agents).get_mut(&place) {
            agent.report = Some(report);
        }
        Ok(())
    }

    /// Whether it is time to look again at the configuration of this guest.
    pub fn may_look(&self, place: Place, now: i64) -> bool {
        let mut agents = lock(&self.agents);
        let Some(agent) = agents.get_mut(&place) else {
            return true;
        };
        let may = (now - agent.looked_at).abs() >= LOOK_SECONDS;
        if may {
            agent.looked_at = now;
        }
        may
    }

    pub async fn remove(&self, place: Place) -> Result<()> {
        lock(&self.codes).remove(&place);
        lock(&self.agents).remove(&place);
        let delete = self.db.call(move |connection| {
            let sql = "DELETE FROM agents WHERE node_id = ?1 AND vmid = ?2";
            connection.execute(sql, params![place.0, place.1])?;
            Ok(())
        });
        delete.await
    }

    /// The database has already dropped the agents of a removed node.
    pub fn remove_node(&self, node_id: i64) {
        lock(&self.codes).retain(|place, _| place.0 != node_id);
        lock(&self.agents).retain(|place, _| place.0 != node_id);
    }
}

/// Whether one of these network cards belongs to the guest. `None` if none of it is known.
pub fn has_card(guest: &GuestView, cards: &str) -> Option<bool> {
    let known = guest.networks.iter().filter(|network| !network.inside);
    let known: Vec<_> = known.filter_map(|network| network.mac.as_ref()).collect();
    if known.is_empty() {
        return None;
    }
    let mut cards = cards.split_whitespace();
    Some(cards.any(|card| known.iter().any(|mac| mac.eq_ignore_ascii_case(card))))
}

/// The address of this server on the network of a node. `None` if agents cannot reach it there.
/// Nothing is sent.
pub async fn own_address(listen: IpAddr, host: &str, port: u16) -> Option<IpAddr> {
    if !listen.is_unspecified() {
        return Some(listen).filter(|ip| !ip.is_loopback());
    }
    let node = lookup_host((host, port)).await.ok()?.next()?;
    let any: IpAddr = match node {
        SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = UdpSocket::bind((any, 0)).await.ok()?;
    socket.connect(node).await.ok()?;
    let own = socket.local_addr().ok()?.ip();
    Some(own).filter(|ip| !ip.is_loopback())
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

    #[tokio::test]
    async fn own_address_can_be_reached() {
        let any = Ipv4Addr::UNSPECIFIED.into();
        let fixed: IpAddr = "192.0.2.5".parse().unwrap();
        assert_eq!(own_address(fixed, "192.0.2.10", 8006).await, Some(fixed));
        let local = Ipv4Addr::LOCALHOST.into();
        assert_eq!(own_address(local, "192.0.2.10", 8006).await, None);
        assert_eq!(own_address(any, "127.0.0.1", 8006).await, None);
    }
}
