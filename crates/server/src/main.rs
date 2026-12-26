use std::net::SocketAddr;
use std::time::Duration;

use localats_core::db::Database;
use localats_core::run_startup_maintenance;
use localats_core::services::resume::cleanup_stale_staging_dirs;
use localats_core::services::storage::{StorageAuditScope, TOMBSTONE_BLOB_RETENTION_DAYS};
use localats_server::{build_router, ServerState};

const STAGING_CLEANUP_INTERVAL: Duration = Duration::from_secs(3600);
const TOMBSTONE_GC_INTERVAL: Duration = Duration::from_secs(24 * 3600);
const GRACEFUL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(25);
const MIN_RECOMMENDED_TOKEN_LEN: usize = 16;

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let bind_raw = std::env::var("LOCALATS_BIND").unwrap_or_else(|_| "127.0.0.1:3000".to_string());
    let addr: SocketAddr = bind_raw.parse()?;
    let loopback_only = addr.ip().is_loopback();

    let auth_token = std::env::var("LOCALATS_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(ref token) = auth_token {
        if token.len() < MIN_RECOMMENDED_TOKEN_LEN {
            eprintln!(
                "WARNING: LOCALATS_TOKEN is shorter than {MIN_RECOMMENDED_TOKEN_LEN} characters ({} chars). \
                 Use a strong random token of at least {MIN_RECOMMENDED_TOKEN_LEN} characters.",
                token.len()
            );
        }
    }

    let allow_insecure_bind = std::env::var("LOCALATS_ALLOW_INSECURE_BIND")
        .ok()
        .map(|s| s.trim() == "1")
        .unwrap_or(false);

    if !loopback_only {
        if auth_token.is_none() && !allow_insecure_bind {
            anyhow::bail!(
                "Refusing to bind to non-loopback address {addr} without LOCALATS_TOKEN set. \
                 Set LOCALATS_TOKEN for authenticated access, or set LOCALATS_ALLOW_INSECURE_BIND=1 to override."
            );
        }
        if auth_token.is_none() {
            eprintln!(
                "WARNING: LocalATS server is binding to non-loopback address {addr} without LOCALATS_TOKEN \
                 (allowed via LOCALATS_ALLOW_INSECURE_BIND=1)!"
            );
        } else {
            eprintln!(
                "WARNING: LocalATS server is serving plain HTTP on non-loopback address {addr} with LOCALATS_TOKEN. \
                 Use TLS via a reverse proxy to protect bearer tokens in transit."
            );
        }
    }

    let db = Database::open_default()?;
    run_startup_maintenance(&db)?;

    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
    let gc_db = db.clone();

    let state = ServerState {
        db,
        auth_token,
        loopback_only,
    };
    let app = build_router(state);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("LocalATS web server listening on http://{addr}");

    let cleanup_handle = tokio::spawn(async move {
        if *shutdown_rx.borrow() {
            return;
        }
        let startup_gc_db = gc_db.clone();
        let mut startup_gc_task = tokio::task::spawn_blocking(move || {
            run_server_tombstone_gc(&startup_gc_db);
        });
        tokio::select! {
            res = &mut startup_gc_task => {
                if let Err(err) = res {
                    eprintln!("Startup tombstone GC task failed: {err}");
                }
            }
            _ = shutdown_rx.changed() => {
                if let Err(err) = startup_gc_task.await {
                    eprintln!("Startup tombstone GC task failed during shutdown: {err}");
                }
                return;
            }
        }

        let mut interval = tokio::time::interval(STAGING_CLEANUP_INTERVAL);
        // First tick fires immediately; skip it because startup maintenance just ran cleanup.
        interval.tick().await;
        let mut last_tombstone_gc = tokio::time::Instant::now();
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let should_run_tombstone_gc =
                        last_tombstone_gc.elapsed() >= TOMBSTONE_GC_INTERVAL;
                    let gc_db_for_task = if should_run_tombstone_gc {
                        Some(gc_db.clone())
                    } else {
                        None
                    };
                    let _ = tokio::task::spawn_blocking(move || {
                        cleanup_stale_staging_dirs(STAGING_CLEANUP_INTERVAL);
                        localats_core::services::files::cleanup_stale_dirs(
                            &localats_core::get_app_data_dir().join("tmp"),
                            STAGING_CLEANUP_INTERVAL,
                        );
                        if let Some(db) = gc_db_for_task {
                            run_server_tombstone_gc(&db);
                        }
                    })
                    .await;
                    if should_run_tombstone_gc {
                        last_tombstone_gc = tokio::time::Instant::now();
                    }
                }
                _ = shutdown_rx.changed() => {
                    break;
                }
            }
        }
    });

    let (drain_tx, mut drain_rx) = tokio::sync::watch::channel(false);
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        let _ = shutdown_tx.send(true);
        let _ = drain_tx.send(true);
    });

    let server = std::future::IntoFuture::into_future(server);
    tokio::pin!(server);
    let drain_timed_out = tokio::select! {
        res = &mut server => {
            res?;
            false
        }
        _ = async {
            let _ = drain_rx.changed().await;
            tokio::time::sleep(GRACEFUL_SHUTDOWN_TIMEOUT).await;
        } => {
            eprintln!(
                "WARNING: Graceful shutdown drain timed out after {}s; forcing exit.",
                GRACEFUL_SHUTDOWN_TIMEOUT.as_secs()
            );
            true
        }
    };

    if drain_timed_out {
        let _ = tokio::time::timeout(Duration::from_secs(1), cleanup_handle).await;
    } else {
        let _ = tokio::time::timeout(Duration::from_secs(5), cleanup_handle).await;
    }

    Ok(())
}

fn run_server_tombstone_gc(db: &Database) {
    let resume_dir = match localats_core::services::resume::get_resume_storage_dir() {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("Tombstone GC skipped: failed to resolve resume storage dir: {err}");
            return;
        }
    };
    let att_dir = match localats_core::services::job_attachments::get_job_description_storage_dir()
    {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("Tombstone GC skipped: failed to resolve job attachment storage dir: {err}");
            return;
        }
    };
    match db.gc_expired_tombstone_blobs(
        StorageAuditScope::Server,
        &resume_dir,
        &att_dir,
        TOMBSTONE_BLOB_RETENTION_DAYS,
        false,
    ) {
        Ok(report) => {
            if report.failed_count > 0 {
                eprintln!(
                    "Tombstone GC completed with errors: deleted={}, failed={}, skipped={}, bytes_freed={}",
                    report.deleted_count,
                    report.failed_count,
                    report.skipped_count,
                    report.bytes_freed
                );
            } else if report.deleted_count > 0 {
                println!(
                    "Tombstone GC complete: deleted={}, failed={}, skipped={}, bytes_freed={}",
                    report.deleted_count,
                    report.failed_count,
                    report.skipped_count,
                    report.bytes_freed
                );
            }
        }
        Err(err) => {
            eprintln!("Tombstone GC failed: {err}");
        }
    }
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
