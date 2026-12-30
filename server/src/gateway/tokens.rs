//! API tokens: their secret, their permissions and when they end.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::Result;
use rusqlite::types::Type;
use rusqlite::{Connection, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::Privilege;
use crate::db::Db;
use crate::guest_store::Guests;
use crate::secrets::random;

/// The user that owns the tokens, as Proxmox would write it.
const OWNER: &str = "rookery@pve";
/// The word, the user and what stands before the secret, in each format.
const FORMS: &[(&str, &str, char)] = &[
    ("PVEAPIToken", OWNER, '='),
    ("PDMAPIToken", "rookery@pdm", ':'),
];
/// The last use is written at most this often, to avoid a write on every request.
const USE_SECONDS: i64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Everywhere,
    Node(i64),
    /// `identity` tells this guest from a later one with the same ID.
    Guest {
        node_id: i64,
        vmid: u32,
        identity: i64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub place: Place,
    pub privileges: Vec<Privilege>,
}

/// What a call is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// It needs a permission for all the nodes.
    Everything,
    Node(i64),
    Guest(i64, u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub last_used: Option<i64>,
    pub grants: Vec<Grant>,
}

/// A permission as the page shows it.
#[derive(Serialize)]
pub struct GrantView {
    node_id: Option<i64>,
    vmid: Option<u32>,
    privileges: Vec<Privilege>,
    /// Its guest is no longer there.
    ended: bool,
}

#[derive(Serialize)]
pub struct TokenView {
    id: i64,
    name: String,
    created_at: i64,
    expires_at: Option<i64>,
    last_used: Option<i64>,
    grants: Vec<GrantView>,
}

#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("Another token has this name")]
    NameTaken,
    #[error("This token does not exist")]
    NotFound,
}

impl Grant {
    fn holds(&self, target: Target, guests: &Guests) -> bool {
        match (self.place, target) {
            (Place::Everywhere, _) => true,
            (Place::Node(id), Target::Node(node_id) | Target::Guest(node_id, _)) => id == node_id,
            (Place::Guest { node_id, vmid, .. }, Target::Guest(node, guest)) => {
                (node_id, vmid) == (node, guest) && !self.ended(guests)
            }
            _ => false,
        }
    }

    fn ended(&self, guests: &Guests) -> bool {
        let Place::Guest {
            node_id,
            vmid,
            identity,
        } = self.place
        else {
            return false;
        };
        guests.identity(node_id, vmid) != Some(identity)
    }
}

impl Token {
    pub fn may(&self, privilege: Privilege, target: Target, guests: &Guests) -> bool {
        self.grants
            .iter()
            .any(|grant| grant.privileges.contains(&privilege) && grant.holds(target, guests))
    }

    /// Whether a permission is for this guest alone.
    pub fn names(&self, node: i64, guest: u32) -> bool {
        self.grants.iter().any(|grant| {
            matches!(grant.place, Place::Guest { node_id, vmid, .. }
                if (node_id, vmid) == (node, guest))
        })
    }

    pub fn reaches(&self, node: Option<i64>, guests: &Guests) -> bool {
        self.grants.iter().any(|grant| match grant.place {
            Place::Everywhere => true,
            Place::Node(id) => node == Some(id),
            Place::Guest { node_id, .. } => node == Some(node_id) && !grant.ended(guests),
        })
    }

    /// The name that Proxmox would show.
    pub fn full_name(&self) -> String {
        format!("{OWNER}!{}", self.name)
    }

    pub fn view(&self, guests: &Guests) -> TokenView {
        let grants = self.grants.iter().map(|grant| {
            let (node_id, vmid) = match grant.place {
                Place::Everywhere => (None, None),
                Place::Node(id) => (Some(id), None),
                Place::Guest { node_id, vmid, .. } => (Some(node_id), Some(vmid)),
            };
            GrantView {
                node_id,
                vmid,
                privileges: grant.privileges.clone(),
                ended: grant.ended(guests),
            }
        });
        TokenView {
            id: self.id,
            name: self.name.clone(),
            created_at: self.created_at,
            expires_at: self.expires_at,
            last_used: self.last_used,
            grants: grants.collect(),
        }
    }
}

struct Entry {
    token: Token,
    hash: Vec<u8>,
    written: Option<i64>,
}

/// All the tokens, in memory and in the database.
#[derive(Clone)]
pub struct Tokens {
    db: Db,
    entries: Arc<Mutex<Vec<Entry>>>,
}

impl Tokens {
    pub async fn load(db: Db) -> Result<Tokens> {
        let entries = db.call(read_all).await?;
        Ok(Tokens {
            db,
            entries: Arc::new(Mutex::new(entries)),
        })
    }

    /// By name.
    pub fn list(&self) -> Vec<Token> {
        let entries = self.lock();
        let mut tokens: Vec<_> = entries.iter().map(|entry| entry.token.clone()).collect();
        tokens.sort_by_cached_key(|token| token.name.to_ascii_lowercase());
        tokens
    }

    /// Returns the secret too. Only its hash stays here.
    pub async fn create(
        &self,
        name: String,
        expires_at: Option<i64>,
        grants: Vec<Grant>,
        now: i64,
    ) -> Result<(Token, String)> {
        let secret = uuid()?;
        let hash = sha256(&secret);
        let mut token = Token {
            id: 0,
            name,
            created_at: now,
            expires_at,
            last_used: None,
            grants,
        };
        let stored = hash.clone();
        let insert = move |connection: &mut Connection| {
            let transaction = connection.transaction()?;
            let result = transaction.execute(
                "INSERT INTO api_tokens (name, hash, created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![token.name, stored, token.created_at, token.expires_at],
            );
            result.map_err(|error| {
                if error.to_string().contains("UNIQUE") {
                    TokenError::NameTaken.into()
                } else {
                    anyhow::Error::from(error)
                }
            })?;
            token.id = transaction.last_insert_rowid();
            write_grants(&transaction, token.id, &token.grants)?;
            transaction.commit()?;
            Ok(token)
        };
        let token = self.db.call(insert).await?;
        let mut entries = self.lock();
        entries.push(Entry {
            token: token.clone(),
            hash,
            written: None,
        });
        entries.sort_by_key(|entry| entry.token.name.to_lowercase());
        Ok((token, secret))
    }

    pub async fn update(
        &self,
        id: i64,
        expires_at: Option<i64>,
        grants: Vec<Grant>,
    ) -> Result<Token> {
        let new = grants.clone();
        let update = move |connection: &mut Connection| {
            let transaction = connection.transaction()?;
            let sql = "UPDATE api_tokens SET expires_at = ?1 WHERE id = ?2";
            if transaction.execute(sql, params![expires_at, id])? == 0 {
                return Err(TokenError::NotFound.into());
            }
            transaction.execute("DELETE FROM api_grants WHERE token_id = ?1", [id])?;
            write_grants(&transaction, id, &new)?;
            transaction.commit()?;
            Ok(())
        };
        self.db.call(update).await?;
        let mut entries = self.lock();
        let entry = entries.iter_mut().find(|entry| entry.token.id == id);
        let token = &mut entry.ok_or(TokenError::NotFound)?.token;
        token.expires_at = expires_at;
        token.grants = grants;
        Ok(token.clone())
    }

    pub async fn revoke(&self, id: i64) -> Result<Token> {
        // It stops at once, even if the database is slow.
        let gone = {
            let mut entries = self.lock();
            let place = entries.iter().position(|entry| entry.token.id == id);
            entries.remove(place.ok_or(TokenError::NotFound)?)
        };
        let delete = move |connection: &mut Connection| {
            connection.execute("DELETE FROM api_tokens WHERE id = ?1", [id])?;
            Ok(())
        };
        if let Err(error) = self.db.call(delete).await {
            // It would come back at the next start, so the page must say that it failed.
            self.lock().push(gone);
            return Err(error);
        }
        Ok(gone.token)
    }

    /// The database has already dropped the permissions for a removed node.
    pub fn remove_node(&self, removed: i64) {
        for entry in self.lock().iter_mut() {
            entry.token.grants.retain(|grant| match grant.place {
                Place::Everywhere => true,
                Place::Node(id) => id != removed,
                Place::Guest { node_id, .. } => node_id != removed,
            });
        }
    }

    /// The token of an `Authorization` header in any format, if it is right and has not expired.
    pub async fn check(&self, header: &str, now: i64) -> Option<Token> {
        let (name, secret) = parse_header(header)?;
        let hash = sha256(&secret);
        let (token, write) = {
            let mut entries = self.lock();
            // Comparing hashes tells nothing about how much of the secret was right.
            let mut entries = entries.iter_mut();
            let entry = entries.find(|entry| entry.token.name == name && entry.hash == hash)?;
            if entry.token.expires_at.is_some_and(|end| end <= now) {
                return None;
            }
            entry.token.last_used = Some(now);
            let write = entry.written.is_none_or(|at| now - at >= USE_SECONDS);
            if write {
                entry.written = Some(now);
            }
            (entry.token.clone(), write)
        };
        if write {
            let id = token.id;
            let sql = "UPDATE api_tokens SET last_used = ?1 WHERE id = ?2";
            let write =
                move |connection: &mut Connection| Ok(connection.execute(sql, params![now, id])?);
            if let Err(error) = self.db.call(write).await {
                tracing::error!("cannot save the last use of a token: {error:#}");
            }
        }
        Some(token)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The names that Proxmox gives to tokens.
pub fn is_token_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    (2..=60).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(plain)
}

/// Name and secret of `PVEAPIToken=rookery@pve!NAME=SECRET` or of
/// `PDMAPIToken=rookery@pdm!NAME:SECRET`. Proxmox also takes a space after the first word, and
/// escaped characters.
fn parse_header(header: &str) -> Option<(String, String)> {
    let header = header.trim();
    let mut forms = FORMS.iter();
    let (word, owner, before_secret) = forms.find(|(word, ..)| header.starts_with(word))?;
    let value = header.strip_prefix(word)?.strip_prefix(['=', ' '])?;
    let value = unescape(value)?;
    let (name, secret) = value.rsplit_once(*before_secret)?;
    let name = name.strip_prefix(owner)?.strip_prefix('!')?;
    Some((name.to_owned(), secret.to_owned()))
}

/// Reads `%21` as `!`.
pub(crate) fn unescape(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        if first != b'%' {
            bytes.push(first);
            rest = after;
            continue;
        }
        let digits = std::str::from_utf8(after.get(..2)?).ok()?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
        rest = &after[2..];
    }
    String::from_utf8(bytes).ok()
}

/// A random UUID, the form of the secrets of Proxmox.
fn uuid() -> Result<String> {
    let mut bytes: [u8; 16] = random()?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let text = hex::encode(bytes);
    let parts = [
        &text[..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..],
    ];
    Ok(parts.join("-"))
}

fn sha256(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

fn write_grants(connection: &Connection, token_id: i64, grants: &[Grant]) -> Result<()> {
    for grant in grants {
        let (node_id, vmid, identity) = match grant.place {
            Place::Everywhere => (None, None, None),
            Place::Node(id) => (Some(id), None, None),
            Place::Guest {
                node_id,
                vmid,
                identity,
            } => (Some(node_id), Some(vmid), Some(identity)),
        };
        let privileges = serde_json::to_string(&grant.privileges)?;
        connection.execute(
            "INSERT INTO api_grants (token_id, node_id, vmid, identity, privileges)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![token_id, node_id, vmid, identity, privileges],
        )?;
    }
    Ok(())
}

fn read_all(connection: &mut Connection) -> Result<Vec<Entry>> {
    let mut statement = connection.prepare(
        "SELECT id, name, hash, created_at, expires_at, last_used FROM api_tokens
         ORDER BY name COLLATE NOCASE",
    )?;
    let entries = statement.query_map([], |row| {
        let last_used = row.get(5)?;
        Ok(Entry {
            token: Token {
                id: row.get(0)?,
                name: row.get(1)?,
                created_at: row.get(3)?,
                expires_at: row.get(4)?,
                last_used,
                grants: Vec::new(),
            },
            hash: row.get(2)?,
            written: last_used,
        })
    })?;
    let mut entries = entries.collect::<Result<Vec<_>, _>>()?;
    let sql = "SELECT node_id, vmid, identity, privileges FROM api_grants WHERE token_id = ?1";
    let mut statement = connection.prepare(sql)?;
    for entry in &mut entries {
        let grants = statement.query_map([entry.token.id], |row| {
            let identity: Option<i64> = row.get(2)?;
            let place = match (row.get(0)?, row.get(1)?, identity) {
                (None, _, _) => Place::Everywhere,
                (Some(id), None, _) => Place::Node(id),
                (Some(node_id), Some(vmid), identity) => Place::Guest {
                    node_id,
                    vmid,
                    identity: identity.unwrap_or(0),
                },
            };
            let privileges: String = row.get(3)?;
            let privileges = serde_json::from_str(&privileges).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(3, Type::Text, Box::new(error))
            })?;
            Ok(Grant { place, privileges })
        })?;
        entry.token.grants = grants.collect::<Result<_, _>>()?;
    }
    Ok(entries)
}
