pub mod agents;
pub mod api;
pub mod auth;
pub mod authority;
pub mod cache;
pub mod clock;
pub mod config;
pub mod console;
pub mod create;
pub mod dashboard;
pub mod db;
pub mod gateway;
pub mod guest_devices;
pub mod guest_disks;
pub mod guest_networks;
pub mod guest_reader;
pub mod guest_settings;
pub mod guest_store;
pub mod guests;
pub mod jobs;
pub mod links;
pub mod nodes;
pub mod poller;
pub mod power;
pub mod pve;
pub mod readings;
pub mod root;
pub mod secrets;
pub mod settings;
pub mod state;
pub mod tasks;
mod tls;
pub mod updates;
pub mod upgrade;
pub mod views;

use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result, bail};
use axum_server::tls_rustls::RustlsConfig;
use rustls::ServerConfig;

use crate::agents::Agents;
use crate::auth::Auth;
use crate::cache::Cache;
use crate::clock::{Clock, SystemClock};
use crate::config::Config;
use crate::console::Consoles;
use crate::dashboard::DashboardStore;
use crate::db::Db;
use crate::gateway::{Record, Tokens};
use crate::guest_store::Guests;
use crate::jobs::Jobs;
use crate::nodes::NodeStore;
use crate::poller::Poller;
use crate::root::Roots;
use crate::secrets::SecretBox;
use crate::settings::SettingsStore;
use crate::updates::Checks;
use crate::upgrade::{Outcome, UpgradeState, Upgrades};
use crate::views::ViewStore;

pub struct Served {
    pub port: u16,
    /// The SHA-256 of the public key of the certificate, in Base64.
    pub pin: String,
}

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: Db,
    pub secrets: SecretBox,
    pub nodes: NodeStore,
    pub guests: Guests,
    pub poller: Poller,
    pub auth: Arc<Auth>,
    pub clock: Arc<dyn Clock>,
    pub cache: Cache<api::ApiError>,
    pub dashboard: DashboardStore,
    pub views: ViewStore,
    pub jobs: Jobs,
    pub roots: Roots,
    pub settings: SettingsStore,
    pub consoles: Consoles,
    pub checks: Checks,
    pub upgrades: Upgrades,
    pub tokens: Tokens,
    pub record: Record,
    /// Where the API answers alone, once it does.
    pub api_port: Arc<OnceLock<u16>>,
    pub agents: Agents,
    /// How the agents find the pages, once they are served.
    pub served: Arc<OnceLock<Served>>,
}

impl AppState {
    pub async fn open(config: Config) -> Result<AppState> {
        Self::open_with(config, Arc::new(SystemClock)).await
    }

    /// The last installation of updates on a node.
    pub fn upgrade_of(&self, node_id: i64) -> Option<UpgradeState> {
        let booted = self.poller.booted_at(node_id);
        self.upgrades.state(&self.nodes, node_id, booted)
    }

    /// Whether the node installs updates now, or can still do it without Rookery.
    pub fn is_upgrading(&self, node_id: i64) -> bool {
        let last = self.upgrade_of(node_id);
        self.checks.is_installing(node_id)
            || last.is_some_and(|last| matches!(last.outcome, None | Some(Outcome::Interrupted)))
    }

    pub async fn open_with(config: Config, clock: Arc<dyn Clock>) -> Result<AppState> {
        let dir = &config.data_dir;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;

        let key_path = dir.join("rookery.key");
        let key_exists = key_path
            .try_exists()
            .with_context(|| format!("cannot read {}", key_path.display()))?;
        let db_path = dir.join("rookery.db");
        // A new key could not open the stored secrets, and would hide the real problem.
        if !key_exists && db_path.exists() {
            bail!(
                "{} is missing, but {} exists. Restore the key file from a backup",
                key_path.display(),
                db_path.display()
            );
        }
        if db_path.exists() {
            check_owner(&db_path)?;
        }
        let secrets = SecretBox::load_or_create(&key_path)?;
        let db = Db::open(&db_path)?;
        let auth = Arc::new(Auth::load(&db).await?);
        let nodes = NodeStore::new(db.clone(), secrets.clone());
        let upgrades = Upgrades::load(&nodes).await?;
        let guests = Guests::new(db.clone());
        let agents = Agents::load(db.clone(), guests.clone(), clock.now()).await?;
        let timing = config.timing.clone();
        let poller = Poller::new(nodes.clone(), guests.clone(), clock.clone(), timing);
        Ok(AppState {
            config: Arc::new(config),
            nodes,
            guests,
            poller,
            secrets,
            auth,
            roots: Roots::default(),
            jobs: Jobs::new(db.clone(), clock.clone()),
            settings: SettingsStore::new(db.clone()),
            consoles: Consoles::default(),
            checks: Checks::default(),
            upgrades,
            record: Record::new(db.clone()),
            api_port: Arc::default(),
            agents,
            served: Arc::default(),
            tokens: Tokens::load(db.clone()).await?,
            clock,
            cache: Cache::default(),
            dashboard: DashboardStore::new(db.clone()),
            views: ViewStore::new(db.clone()),
            db,
        })
    }
}

/// Another user, root included, would leave files the service cannot write.
fn check_owner(db_path: &Path) -> Result<()> {
    let owner = std::fs::metadata(db_path)?.uid();
    let user = std::fs::metadata("/proc/self")?.uid();
    if owner != user {
        bail!(
            "{} belongs to another system user. Run this command as that user, for example with: runuser -u rookery -- rookery",
            db_path.display()
        );
    }
    Ok(())
}

/// Stops the polls and the actions when the server ends, whatever the reason.
struct StopAll(Poller, Jobs);

impl Drop for StopAll {
    fn drop(&mut self) {
        self.0.stop();
        self.1.stop();
    }
}

/// Opens the port of the API. Something else can have it, for example Proxmox itself. The
/// pages work all the same, and serve the API too.
pub fn listen_for_api(address: SocketAddr) -> Option<TcpListener> {
    match TcpListener::bind(address) {
        Ok(listener) => {
            tracing::info!("API on https://{address}/api2/json");
            Some(listener)
        }
        Err(error) => {
            tracing::warn!(
                "the API cannot use {address}: {error}. It answers on the port of the pages"
            );
            None
        }
    }
}

/// Polls the nodes and answers HTTPS requests until the task is dropped. Only the API
/// answers on `api`.
pub async fn serve(state: AppState, listener: TcpListener, api: Option<TcpListener>) -> Result<()> {
    listener.set_nonblocking(true)?;
    let (config, pin) = tls::server_config(&state).await?;
    let port = listener.local_addr()?.port();
    let _ = state.served.set(Served { port, pin });
    let _stop = StopAll(state.poller.clone(), state.jobs.clone());
    state.poller.start().await?;
    state.jobs.resume(&state).await?;
    let app = api::router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let tls = RustlsConfig::from_config(config.clone());
    let pages = axum_server::from_tcp_rustls(listener, tls)?.serve(app);
    let Some(api) = api else {
        return Ok(pages.await?);
    };
    api.set_nonblocking(true)?;
    let _ = state.api_port.set(api.local_addr()?.port());
    // HTTP/2 has no text in the status line, where Proxmox puts its errors.
    let mut config = ServerConfig::clone(&config);
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let tls = RustlsConfig::from_config(Arc::new(config));
    let api = axum_server::from_tcp_rustls(api, tls)?.serve(api::gateway_alone(state));
    tokio::try_join!(pages, api)?;
    Ok(())
}
