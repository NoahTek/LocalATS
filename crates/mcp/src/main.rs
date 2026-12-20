#![deny(clippy::print_stdout)]

use std::path::PathBuf;

use anyhow::Context;
use clap::{Parser, ValueEnum};
use localats_core::{db::Database, init_app_runtime};
use tracing_subscriber::EnvFilter;

use localats_mcp::McpState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Transport {
    Stdio,
    Http,
}

#[derive(Debug, Parser)]
#[command(name = "localats-mcp", about = "LocalATS Model Context Protocol (MCP) server")]
struct Cli {
    /// Override the LocalATS data directory (sets LOCALATS_DATA_DIR).
    #[arg(long, env = "LOCALATS_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Path to a specific SQLite database file (defaults to <data_dir>/local_ats.db).
    #[arg(long, env = "LOCALATS_DB_PATH")]
    db_path: Option<PathBuf>,

    /// MCP transport to serve.
    #[arg(long, value_enum, default_value_t = Transport::Stdio, env = "LOCALATS_MCP_TRANSPORT")]
    transport: Transport,

    /// Bind address for Streamable HTTP transport.
    #[arg(long, default_value = "127.0.0.1:3001", env = "LOCALATS_BIND")]
    bind: String,

    /// Optional Bearer authentication token for Streamable HTTP transport.
    #[arg(long, env = "LOCALATS_TOKEN")]
    token: Option<String>,

    /// Allow binding Streamable HTTP transport to a non-loopback IP without a token.
    #[arg(long, default_value_t = false)]
    allow_insecure_bind: bool,

    /// Run in read-only mode (disables all mutating tools).
    #[arg(long, default_value_t = false, env = "LOCALATS_MCP_READ_ONLY")]
    read_only: bool,

    /// Disable automatic sample data seeding on an empty database.
    #[arg(long, default_value_t = false)]
    no_seed: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    if let Some(ref data_dir) = cli.data_dir {
        // SAFETY: Called at startup before spawning any worker threads or reading env vars.
        unsafe {
            std::env::set_var("LOCALATS_DATA_DIR", data_dir);
        }
    }

    let db = match cli.db_path {
        Some(ref path) => Database::open(path)
            .with_context(|| format!("Failed to open database at {}", path.display()))?,
        None => Database::open_default().context("Failed to open default LocalATS database")?,
    };

    init_app_runtime(&db, !cli.no_seed).context("Failed to initialize app runtime")?;

    let state = McpState::new(db, cli.read_only);

    tracing::info!(
        transport = ?cli.transport,
        read_only = cli.read_only,
        no_seed = cli.no_seed,
        "localats-mcp initialized"
    );

    match cli.transport {
        Transport::Stdio => localats_mcp::serve_stdio(state).await?,
        Transport::Http => {
            localats_mcp::serve_http(state, &cli.bind, cli.token, cli.allow_insecure_bind).await?
        }
    }

    Ok(())
}
