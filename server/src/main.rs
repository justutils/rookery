use std::net::TcpListener;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use rookery::AppState;
use rookery::config::Config;
use tokio::signal::unix::{SignalKind, signal};
use tracing::Level;
use tracing_subscriber::filter::{FilterExt, filter_fn};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// How long an installation of updates can hold Rookery. Systemd waits 90 seconds.
const STOPPING: Duration = Duration::from_secs(60);

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the console
    Serve {
        #[arg(long, default_value = "/etc/rookery/config.toml")]
        config: PathBuf,
    },
    /// Remove the administrator password and end every session
    ResetPassword {
        #[arg(long, default_value = "/etc/rookery/config.toml")]
        config: PathBuf,
    },
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    log(std::env::var("RUST_LOG").ok()).init();
    match Cli::parse().command {
        Command::Serve { config } => serve(Config::load(&config)?).await,
        Command::ResetPassword { config } => {
            let state = AppState::open(Config::load(&config)?).await?;
            rookery::auth::reset_password(&state.db).await?;
            println!("Password removed. Restart the service, then read the new code in its log.");
            Ok(())
        }
    }
}

async fn serve(config: Config) -> Result<()> {
    let (address, api) = (config.listen, config.api_address());
    let state = AppState::open(config).await?;
    if let Some(code) = state.auth.setup_code() {
        tracing::info!("no password yet. Open the console and enter this code: {code}");
    }
    let listener =
        TcpListener::bind(address).with_context(|| format!("cannot listen on {address}"))?;
    tracing::info!("listening on https://{address}");
    let api = api.and_then(rookery::listen_for_api);
    let mut terminate = signal(SignalKind::terminate())?;
    let upgrades = state.upgrades.clone();
    let stop = async {
        tokio::select! {
            _ = terminate.recv() => (),
            _ = tokio::signal::ctrl_c() => (),
        }
        upgrades.wait(STOPPING).await;
    };
    tokio::select! {
        result = rookery::serve(state, listener, api) => result,
        () = stop => Ok(()),
    }
}

/// What `RUST_LOG` asks, apart from the requests of the consoles: they have the token.
fn log(wanted: Option<String>) -> impl SubscriberInitExt {
    let wanted = wanted.and_then(|wanted| EnvFilter::try_new(wanted).ok());
    let wanted = wanted.unwrap_or_else(|| EnvFilter::new("info"));
    let safe = filter_fn(|event| {
        let target = event.target();
        let socket = target.starts_with("tungstenite") || target.starts_with("tokio_tungstenite");
        !socket || *event.level() <= Level::INFO
    });
    let output = tracing_subscriber::fmt::layer().with_filter(wanted.and(safe));
    tracing_subscriber::registry().with(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_requests_are_never_logged() {
        for wanted in ["trace", "tungstenite=trace", "tungstenite::handshake=trace"] {
            let _log = log(Some(wanted.to_owned())).set_default();
            let logged = tracing::enabled!(target: "tungstenite::handshake::client", Level::TRACE);
            assert!(!logged, "{wanted}");
        }
    }
}
