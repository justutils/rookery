//! The Proxmox servers saved in Rookery.

use std::net::{Ipv4Addr, Ipv6Addr};

use anyhow::{Result, bail};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::db::{Db, get_setting, set_setting};
use crate::pve::{Endpoint, PveClient, Token};
use crate::secrets::SecretBox;
use crate::state::{Mode, Saved, Transition};

const DEFAULT_PORT: u16 = 8006;
pub const LAST_PREFIX: u16 = 999;
const GIVEN_PREFIX: &str = "last_api_prefix";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Node {
    pub id: i64,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub pve_node: String,
    pub fingerprint: String,
    pub token_id: String,
    pub mode: Mode,
    pub mac: Option<String>,
    pub broadcast: Option<Ipv4Addr>,
    /// Whether Rookery itself runs on this node.
    pub hosts_panel: bool,
    /// The first digits of the IDs of its guests in the API, from 1 to 999.
    /// In a new node, 0 asks for the next one.
    pub api_prefix: u16,
    /// Its name in the API, when the one of Proxmox is not good.
    pub api_name: Option<String>,
    /// The group exists as long as a node has it.
    pub group: Option<String>,
}

impl Node {
    pub fn name_in_api(&self) -> &str {
        self.api_name.as_deref().unwrap_or(&self.pve_node)
    }
}

#[derive(Clone)]
pub struct NodeStore {
    pub(crate) db: Db,
    secrets: SecretBox,
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("Another server has this name")]
    NameTaken,
    #[error("This server was added already")]
    AddressTaken,
    #[error("Another server has this prefix")]
    PrefixTaken,
    #[error("Another server has this name in the API")]
    ApiNameTaken,
    #[error("This server does not exist")]
    NotFound,
}

/// A group is one folder of PDM, so its name is not a path.
pub fn is_group(name: &str) -> bool {
    let wrong = |c: char| c == '/' || c.is_control();
    !name.is_empty() && name.trim() == name && name.chars().count() <= 60 && !name.contains(wrong)
}

const COLUMNS: &str = "id, name, host, port, pve_node, fingerprint, token_id, mode, mac, \
                       broadcast, hosts_panel, api_prefix, api_name, grouped";

impl NodeStore {
    pub fn new(db: Db, secrets: SecretBox) -> NodeStore {
        NodeStore { db, secrets }
    }

    pub async fn list(&self) -> Result<Vec<Node>> {
        self.db
            .call(|connection| {
                let sql = format!("SELECT {COLUMNS} FROM nodes ORDER BY name COLLATE NOCASE");
                let mut statement = connection.prepare(&sql)?;
                let nodes = statement.query_map([], read_node)?;
                Ok(nodes.collect::<Result<_, _>>()?)
            })
            .await
    }

    pub async fn get(&self, id: i64) -> Result<Option<Node>> {
        self.db.call(move |connection| find(connection, id)).await
    }

    /// Saves a new node. `node.id` is ignored.
    pub async fn insert(&self, mut node: Node, secret: String) -> Result<Node> {
        let secrets = self.secrets.clone();
        self.db
            .call(move |connection| {
                let transaction = connection.transaction()?;
                release_panel_host(&transaction, &node)?;
                check_api_name(&transaction, &node)?;
                if node.api_prefix == 0 {
                    node.api_prefix = next_prefix(&transaction)?;
                }
                let result = transaction.execute(
                    "INSERT INTO nodes (name, host, port, pve_node, fingerprint, token_id, mode,
                                        mac, broadcast, hosts_panel, api_prefix, api_name,
                                        grouped, token_secret)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                             x'')",
                    params![
                        node.name,
                        node.host,
                        node.port,
                        node.pve_node,
                        node.fingerprint,
                        node.token_id,
                        node.mode.as_str(),
                        node.mac,
                        node.broadcast.map(|address| address.to_string()),
                        node.hosts_panel,
                        node.api_prefix,
                        node.api_name,
                        node.group,
                    ],
                );
                result.map_err(taken)?;
                keep_prefix(&transaction, node.api_prefix)?;
                let id = transaction.last_insert_rowid();
                save_secret(&transaction, &secrets, id, &secret)?;
                transaction.commit()?;
                Ok(Node { id, ..node })
            })
            .await
    }

    /// Saves the changes. Without a secret, the one already saved stays.
    pub async fn update(&self, node: Node, secret: Option<String>) -> Result<Node> {
        let secrets = self.secrets.clone();
        self.db
            .call(move |connection| {
                let transaction = connection.transaction()?;
                release_panel_host(&transaction, &node)?;
                check_api_name(&transaction, &node)?;
                let result = transaction.execute(
                    "UPDATE nodes SET name = ?1, host = ?2, port = ?3, pve_node = ?4,
                                      fingerprint = ?5, token_id = ?6, mode = ?7, mac = ?8,
                                      broadcast = ?9, hosts_panel = ?10,
                                      api_prefix = ?11, api_name = ?12, grouped = ?13
                     WHERE id = ?14",
                    params![
                        node.name,
                        node.host,
                        node.port,
                        node.pve_node,
                        node.fingerprint,
                        node.token_id,
                        node.mode.as_str(),
                        node.mac,
                        node.broadcast.map(|address| address.to_string()),
                        node.hosts_panel,
                        node.api_prefix,
                        node.api_name,
                        node.group,
                        node.id,
                    ],
                );
                if result.map_err(taken)? == 0 {
                    bail!(SaveError::NotFound);
                }
                keep_prefix(&transaction, node.api_prefix)?;
                if let Some(secret) = secret {
                    save_secret(&transaction, &secrets, node.id, &secret)?;
                }
                transaction.commit()?;
                Ok(node)
            })
            .await
    }

    /// Returns false when there is no such node.
    pub async fn delete(&self, id: i64) -> Result<bool> {
        self.db
            .call(move |c| Ok(c.execute("DELETE FROM nodes WHERE id = ?1", [id])? == 1))
            .await
    }

    pub async fn secret(&self, id: i64) -> Result<String> {
        let secrets = self.secrets.clone();
        self.db
            .call(move |connection| {
                let sql = "SELECT token_secret FROM nodes WHERE id = ?1";
                let sealed: Option<Vec<u8>> = connection
                    .query_row(sql, [id], |row| row.get(0))
                    .optional()?;
                let sealed = sealed.ok_or(SaveError::NotFound)?;
                Ok(String::from_utf8(secrets.open(&context(id), &sealed)?)?)
            })
            .await
    }

    pub async fn saved_state(&self, id: i64) -> Result<Saved> {
        self.db
            .call(move |connection| {
                let sql = "SELECT stopped_by_user, transition, transition_since, start_failed
                           FROM nodes WHERE id = ?1";
                let saved = connection.query_row(sql, [id], |row| {
                    let transition: Option<String> = row.get(1)?;
                    let transition = transition.and_then(|name| Transition::from_name(&name));
                    let since: Option<i64> = row.get(2)?;
                    Ok(Saved {
                        stopped_by_user: row.get(0)?,
                        transition: transition.zip(since),
                        start_failed: row.get(3)?,
                    })
                });
                Ok(saved.optional()?.unwrap_or_default())
            })
            .await
    }

    pub async fn save_state(&self, id: i64, saved: Saved) -> Result<()> {
        self.db
            .call(move |connection| {
                connection.execute(
                    "UPDATE nodes SET stopped_by_user = ?1, transition = ?2,
                                      transition_since = ?3, start_failed = ?4
                     WHERE id = ?5",
                    params![
                        saved.stopped_by_user,
                        saved.transition.map(|(transition, _)| transition.as_str()),
                        saved.transition.map(|(_, since)| since),
                        saved.start_failed,
                        id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn client(&self, id: i64) -> Result<PveClient> {
        let node = self.get(id).await?.ok_or(SaveError::NotFound)?;
        let token = Token {
            id: node.token_id,
            secret: self.secret(id).await?,
        };
        let endpoint = Endpoint {
            host: node.host,
            port: node.port,
        };
        Ok(PveClient::new(endpoint, &node.fingerprint, token)?)
    }
}

fn find(connection: &Connection, id: i64) -> Result<Option<Node>> {
    let sql = format!("SELECT {COLUMNS} FROM nodes WHERE id = ?1");
    Ok(connection.query_row(&sql, [id], read_node).optional()?)
}

fn read_node(row: &Row<'_>) -> rusqlite::Result<Node> {
    let broadcast: Option<String> = row.get(9)?;
    Ok(Node {
        id: row.get(0)?,
        name: row.get(1)?,
        host: row.get(2)?,
        port: row.get(3)?,
        pve_node: row.get(4)?,
        fingerprint: row.get(5)?,
        token_id: row.get(6)?,
        mode: row.get(7)?,
        mac: row.get(8)?,
        broadcast: broadcast.and_then(|text| text.parse().ok()),
        hosts_panel: row.get(10)?,
        api_prefix: row.get(11)?,
        api_name: row.get(12)?,
        group: row.get(13)?,
    })
}

/// Rookery runs on one node only, so the last choice wins.
fn release_panel_host(connection: &Connection, node: &Node) -> Result<()> {
    if node.hosts_panel {
        connection.execute("UPDATE nodes SET hosts_panel = 0", [])?;
    }
    Ok(())
}

/// The prefix after the last one given. The one of a removed node comes back only when
/// there are no others, because scripts may still use its IDs.
fn next_prefix(connection: &Connection) -> Result<u16> {
    let mut statement = connection.prepare("SELECT api_prefix FROM nodes")?;
    let used = statement.query_map([], |row| row.get(0))?;
    let used = used.collect::<Result<Vec<u16>, _>>()?;
    let next = last_prefix(connection)? + 1;
    (next..=LAST_PREFIX)
        .chain(1..=LAST_PREFIX)
        .find(|prefix| !used.contains(prefix))
        .ok_or_else(|| SaveError::PrefixTaken.into())
}

fn last_prefix(connection: &Connection) -> Result<u16> {
    let last = get_setting(connection, GIVEN_PREFIX)?.unwrap_or_default();
    Ok(std::str::from_utf8(&last)?.parse().unwrap_or(0))
}

fn keep_prefix(connection: &Connection, prefix: u16) -> Result<()> {
    if prefix > last_prefix(connection)? {
        set_setting(connection, GIVEN_PREFIX, prefix.to_string().as_bytes())?;
    }
    Ok(())
}

/// A chosen name must be free. Two nodes with the same name in Proxmox can be saved:
/// the API serves one of them, and the page asks for a name for the other.
fn check_api_name(connection: &Connection, node: &Node) -> Result<()> {
    let Some(name) = &node.api_name else {
        return Ok(());
    };
    let sql = "SELECT COUNT(*) FROM nodes
               WHERE id != ?1 AND COALESCE(api_name, pve_node) = ?2 COLLATE NOCASE";
    let others: i64 = connection.query_row(sql, params![node.id, name], |row| row.get(0))?;
    if others > 0 {
        bail!(SaveError::ApiNameTaken);
    }
    Ok(())
}

fn save_secret(connection: &Connection, secrets: &SecretBox, id: i64, secret: &str) -> Result<()> {
    connection.execute(
        "UPDATE nodes SET token_secret = ?1 WHERE id = ?2",
        params![secrets.seal(&context(id), secret.as_bytes())?, id],
    )?;
    Ok(())
}

fn context(id: i64) -> String {
    format!("node:{id}")
}

fn taken(error: rusqlite::Error) -> anyhow::Error {
    let text = error.to_string();
    if text.contains("UNIQUE") && text.contains("nodes.name") {
        SaveError::NameTaken.into()
    } else if text.contains("UNIQUE") && text.contains("nodes.host") {
        SaveError::AddressTaken.into()
    } else if text.contains("UNIQUE") && text.contains("nodes.api_prefix") {
        SaveError::PrefixTaken.into()
    } else {
        error.into()
    }
}

impl FromSql for Mode {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "always" => Ok(Mode::Always),
            "on_demand" => Ok(Mode::OnDemand),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

/// Reads an address as people paste it, with or without scheme, port and page.
pub fn parse_endpoint(input: &str) -> Result<Endpoint, String> {
    let invalid = || "The address is not valid".to_owned();
    let text = input.trim();
    let text = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    let text = text.split(['/', '?', '#']).next().unwrap_or_default();

    if let Ok(address) = text.parse::<Ipv6Addr>() {
        return Ok(Endpoint {
            host: address.to_string(),
            port: DEFAULT_PORT,
        });
    }
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (address, rest) = rest.split_once(']').ok_or_else(invalid)?;
        let address: Ipv6Addr = address.parse().map_err(|_| invalid())?;
        let port = match rest {
            "" => None,
            rest => Some(rest.strip_prefix(':').ok_or_else(invalid)?),
        };
        (address.to_string(), port)
    } else {
        let (host, port) = match text.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        };
        if !is_host_name(host) {
            return Err(invalid());
        }
        (host.to_ascii_lowercase(), port)
    };
    let port = match port {
        None => DEFAULT_PORT,
        Some(port) => match port.parse() {
            Ok(0) | Err(_) => return Err("The port is not valid".to_owned()),
            Ok(port) => port,
        },
    };
    Ok(Endpoint { host, port })
}

pub fn is_host_name(text: &str) -> bool {
    text.len() <= 253
        && text.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// The names that Proxmox gives to its nodes.
pub fn is_node_name(text: &str) -> bool {
    text.len() <= 63 && !text.contains('.') && is_host_name(text)
}

/// Reads a token. A whole token pasted as the ID is split in its two parts.
pub fn parse_token(id: &str, secret: &str) -> Result<Token, String> {
    let (mut id, mut secret) = (id.trim(), secret.trim());
    id = id.strip_prefix("PVEAPIToken=").unwrap_or(id);
    if let Some((left, right)) = id.split_once('=') {
        id = left;
        if secret.is_empty() {
            secret = right;
        }
    }
    let part = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_graphic() && !matches!(c, '!' | '@' | ':' | '/' | '='))
    };
    let well_formed = id
        .split_once('!')
        .and_then(|(user, name)| Some((user.rsplit_once('@')?, name)))
        .is_some_and(|((user, realm), name)| {
            // A user name can hold an @, as in name@example.com@realm.
            user.split('@').all(part) && part(realm) && part(name)
        });
    if !well_formed {
        return Err("The token ID must look like user@realm!name".to_owned());
    }
    if secret.is_empty() {
        return Err("The token secret is missing".to_owned());
    }
    if !secret.chars().all(|c| c.is_ascii_graphic()) {
        return Err("The token secret has characters it cannot have".to_owned());
    }
    Ok(Token {
        id: id.to_owned(),
        secret: secret.to_owned(),
    })
}

pub fn parse_mac(input: &str) -> Result<[u8; 6], String> {
    let invalid = || "The MAC address must look like 02:00:00:00:00:01".to_owned();
    let bytes = parse_hex_pairs(input).ok_or_else(invalid)?;
    bytes.try_into().map_err(|_| invalid())
}

pub fn parse_fingerprint(input: &str) -> Result<String, String> {
    match parse_hex_pairs(input) {
        Some(bytes) if bytes.len() == 32 => Ok(input.trim().replace('-', ":").to_uppercase()),
        _ => Err("The certificate fingerprint is not valid".to_owned()),
    }
}

fn parse_hex_pairs(input: &str) -> Option<Vec<u8>> {
    input
        .trim()
        .split([':', '-'])
        .map(|pair| hex::decode(pair).ok().filter(|bytes| bytes.len() == 1))
        .map(|bytes| bytes.map(|bytes| bytes[0]))
        .collect()
}

pub fn format_mac(mac: [u8; 6]) -> String {
    mac.map(|byte| format!("{byte:02x}")).join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_accepts_pasted_url() {
        let cases = [
            ("https://192.0.2.10:8006/", "192.0.2.10", 8006),
            (" 192.0.2.10 ", "192.0.2.10", 8006),
            ("192.0.2.10:443", "192.0.2.10", 443),
            (
                "https://PVE.example.com:8006/#v1:0:18:4",
                "pve.example.com",
                8006,
            ),
            ("[2001:db8::1]:8006", "2001:db8::1", 8006),
            ("https://[2001:db8::1]/", "2001:db8::1", 8006),
            ("2001:db8::1", "2001:db8::1", 8006),
        ];
        for (input, host, port) in cases {
            let host = host.to_owned();
            assert_eq!(
                parse_endpoint(input),
                Ok(Endpoint { host, port }),
                "{input}"
            );
        }
        for input in [
            "",
            "https://",
            "a b",
            "192.0.2.10:x",
            "192.0.2.10:0",
            "user@host",
            "a_b/é",
        ] {
            assert!(parse_endpoint(input).is_err(), "{input}");
        }
    }

    #[test]
    fn token_accepts_pasted_whole() {
        for id in ["user@pve!panel=uuid", "PVEAPIToken=user@pve!panel=uuid"] {
            let token = parse_token(id, "").unwrap();
            assert_eq!(
                (token.id.as_str(), token.secret.as_str()),
                ("user@pve!panel", "uuid")
            );
        }
        let token = parse_token(" user@pve!panel ", " uuid\n").unwrap();
        assert_eq!(
            (token.id.as_str(), token.secret.as_str()),
            ("user@pve!panel", "uuid")
        );
        for (id, secret) in [
            ("user@pve!panel", ""),
            ("user@pve", "uuid"),
            ("user!panel", "uuid"),
            ("user@pve!panel", "a b"),
        ] {
            assert!(parse_token(id, secret).is_err(), "{id} {secret}");
        }
    }

    #[test]
    fn mac_accepts_both_separators() {
        let expected = Ok([2, 0, 0, 0, 0, 0xab]);
        assert_eq!(parse_mac("02:00:00:00:00:AB"), expected);
        assert_eq!(parse_mac(" 02-00-00-00-00-ab "), expected);
        for input in [
            "",
            "02:00:00:00:00",
            "02:00:00:00:00:0g",
            "02:00:00:00:00:01:02",
            "2:0:0:0:0:+1",
        ] {
            assert!(parse_mac(input).is_err(), "{input}");
        }
    }

    #[test]
    fn fingerprint_is_normalized() {
        let text = ["ab"; 32].join(":");
        assert_eq!(parse_fingerprint(&text), Ok(text.to_uppercase()));
        assert!(parse_fingerprint("AB:CD").is_err());
        assert!(parse_fingerprint(&["zz"; 32].join(":")).is_err());
    }
}
