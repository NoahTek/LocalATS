use std::net::SocketAddr;
use std::time::Duration;

use localats_core::db::Database;
use localats_core::seed::seed_sample_data_if_empty;
use localats_core::services::resume::cleanup_stale_staging_dirs;
use localats_server::{build_router, ServerState};

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let bind_raw = std::env::var("LOCALATS_BIND").unwrap_or_else(|_| "127.0.0.1:3000".to_string());
    let addr: SocketAddr = bind_raw.parse()?;
    let loopback_only = addr.ip().is_loopback();

    let auth_token = std::env::var("LOCALATS_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if !loopback_only && auth_token.is_none() {
        eprintln!(
            "WARNING: LocalATS server is binding to non-loopback address {addr} without LOCALATS_TOKEN set!"
        );
    }

    cleanup_stale_staging_dirs(Duration::from_secs(24 * 3600));

    let db = Database::open_default()?;
    let should_seed = std::env::var("LOCALATS_SEED")
        .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "no"))
        .unwrap_or(true);
    if should_seed {
        seed_sample_data_if_empty(&db)?;
    }

    let state = ServerState {
        db,
        auth_token,
        loopback_only,
    };
    let app = build_router(state);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("LocalATS web server listening on http://{addr}");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
