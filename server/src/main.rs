use std::net::TcpListener;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use rookery::AppState;
use rookery::config::Config;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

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
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    match Cli::parse().command {
        Command::Serve { config } => serve(Config::load(&config)?).await,
    }
}

async fn serve(config: Config) -> Result<()> {
    let address = config.listen;
    let state = AppState::open(config).await?;
    let listener =
        TcpListener::bind(address).with_context(|| format!("cannot listen on {address}"))?;
    tracing::info!("listening on https://{address}");
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = rookery::serve(state, listener) => result,
        _ = terminate.recv() => Ok(()),
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}
