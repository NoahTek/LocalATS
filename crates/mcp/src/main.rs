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
#[command(
    name = "localats-mcp",
    about = "LocalATS Model Context Protocol (MCP) server"
)]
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
    /// Prefer setting LOCALATS_TOKEN in the environment rather than passing --token on the command line (argv is visible to local processes).
    #[arg(long, env = "LOCALATS_TOKEN", hide_env_values = true)]
    token: Option<String>,

    /// Allow binding Streamable HTTP transport to a non-loopback IP without a token.
    #[arg(long, default_value_t = false)]
    allow_insecure_bind: bool,

    /// Allowed root directories for resume ingestion (repeatable or comma-separated).
    #[arg(
        long = "ingest-root",
        env = "LOCALATS_INGEST_ROOTS",
        value_delimiter = ','
    )]
    ingest_roots: Vec<PathBuf>,

    /// Explicitly allow ingesting resumes from any local path in stdio mode when no --ingest-root is set.
    #[arg(long, default_value_t = false)]
    allow_any_ingest_root: bool,

    /// Allowed Host header values for HTTP transport (comma-separated).
    #[arg(long, value_delimiter = ',')]
    allowed_hosts: Vec<String>,

    /// Run in read-only mode (disables all mutating tools).
    #[arg(long, default_value_t = false, env = "LOCALATS_MCP_READ_ONLY")]
    read_only: bool,

    /// Disable automatic sample data seeding on an empty database.
    #[arg(long, default_value_t = false)]
    no_seed: bool,
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let passed_token_via_argv = std::env::args_os()
        .any(|arg| arg == "--token" || arg.to_str().is_some_and(|s| s.starts_with("--token=")));
    let cli = Cli::parse();

    if passed_token_via_argv && cli.token.is_some() {
        tracing::warn!(
            "WARNING: --token was passed on the command line and may be visible to other local users via process listings; prefer the LOCALATS_TOKEN environment variable"
        );
    }

    if cli.transport == Transport::Http && cli.allow_any_ingest_root {
        anyhow::bail!(
            "--allow-any-ingest-root is only permitted with --transport stdio; configure --ingest-root for HTTP transport"
        );
    }

    if let Some(ref data_dir) = cli.data_dir {
        // SAFETY: Called before constructing the Tokio runtime or spawning any worker threads.
        unsafe {
            std::env::set_var("LOCALATS_DATA_DIR", data_dir);
        }
    } else if cli.db_path.is_some() {
        tracing::warn!(
            "db_path is set without data_dir; resume storage and staging still use the default LOCALATS_DATA_DIR"
        );
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("Failed to build Tokio runtime")?;

    runtime.block_on(async move {
        let db = match cli.db_path {
            Some(ref path) => Database::open(path)
                .with_context(|| format!("Failed to open database at {}", path.display()))?,
            None => Database::open_default().context("Failed to open default LocalATS database")?,
        };

        init_app_runtime(&db, !cli.no_seed).context("Failed to initialize app runtime")?;

        let require_ingest_roots = match cli.transport {
            Transport::Http => true,
            Transport::Stdio => !cli.allow_any_ingest_root,
        };

        let state = McpState::new(db, cli.read_only)
            .with_ingest_roots(cli.ingest_roots)
            .with_require_ingest_roots(require_ingest_roots);

        if cli.transport == Transport::Stdio
            && cli.allow_any_ingest_root
            && state.ingest_roots.is_empty()
        {
            tracing::warn!(
                "WARNING: --allow-any-ingest-root is enabled in stdio mode with no --ingest-root; arbitrary local files may be ingested"
            );
        }

        tracing::info!(
            transport = ?cli.transport,
            read_only = cli.read_only,
            no_seed = cli.no_seed,
            ingest_root_count = state.ingest_roots.len(),
            require_ingest_roots = state.require_ingest_roots,
            "localats-mcp initialized"
        );

        match cli.transport {
            Transport::Stdio => localats_mcp::serve_stdio(state).await?,
            Transport::Http => {
                localats_mcp::serve_http(
                    state,
                    &cli.bind,
                    cli.token,
                    cli.allow_insecure_bind,
                    cli.allowed_hosts,
                )
                .await?
            }
        }

        Ok(())
    })
}
