use std::net::SocketAddr;
use std::time::Duration;

use localats_core::db::Database;
use localats_core::run_startup_maintenance;
use localats_core::services::resume::cleanup_stale_staging_dirs;
use localats_core::services::storage::{StorageAuditScope, TOMBSTONE_BLOB_RETENTION_DAYS};
use localats_server::{build_router, ServerState};
use tracing_subscriber::EnvFilter;

const STAGING_CLEANUP_INTERVAL: Duration = Duration::from_secs(3600);
const TOMBSTONE_GC_INTERVAL: Duration = Duration::from_secs(24 * 3600);
const ORPHAN_DOTFILE_MAX_AGE: Duration = Duration::from_secs(3600);
const GRACEFUL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(25);
const MIN_RECOMMENDED_TOKEN_LEN: usize = 16;
const PLACEHOLDER_TOKENS: &[&str] = &[
    "replace-with-a-strong-random-token",
    "replace-with-output-of-openssl-rand-hex-32",
    "replace-me",
    "changeme",
    "change-me",
    "your-token-here",
    "your-secret-token",
    "example-token",
];

fn validate_auth_token(token: &str) -> anyhow::Result<Option<String>> {
    let lower = token.to_ascii_lowercase();
    if PLACEHOLDER_TOKENS.contains(&lower.as_str()) {
        anyhow::bail!(
            "Refusing to start with placeholder LOCALATS_TOKEN value. \
             Generate a strong random token (for example: `openssl rand -hex 32`)."
        );
    }
    if token.len() < MIN_RECOMMENDED_TOKEN_LEN {
        return Ok(Some(format!(
            "WARNING: LOCALATS_TOKEN is shorter than {MIN_RECOMMENDED_TOKEN_LEN} characters ({} chars). \
             Use a strong random token of at least {MIN_RECOMMENDED_TOKEN_LEN} characters.",
            token.len()
        )));
    }
    Ok(None)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let bind_raw = std::env::var("LOCALATS_BIND").unwrap_or_else(|_| "127.0.0.1:3000".to_string());
    let addr: SocketAddr = bind_raw.parse()?;
    let loopback_only = addr.ip().is_loopback();

    let auth_token = std::env::var("LOCALATS_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(ref token) = auth_token {
        if let Some(warning) = validate_auth_token(token)? {
            tracing::warn!("{warning}");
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
            tracing::warn!(
                %addr,
                "LocalATS server is binding to non-loopback address {addr} without LOCALATS_TOKEN \
                 (allowed via LOCALATS_ALLOW_INSECURE_BIND=1)!"
            );
        } else {
            tracing::warn!(
                %addr,
                "LocalATS server is serving plain HTTP on non-loopback address {addr} with LOCALATS_TOKEN. \
                 Use TLS via a reverse proxy to protect bearer tokens in transit."
            );
        }
    } else if auth_token.is_none() {
        tracing::warn!(
            %addr,
            "LocalATS server is binding to loopback address {addr} without LOCALATS_TOKEN. \
             If this server sits behind a reverse proxy that rewrites the Host header, set LOCALATS_TOKEN \
             to prevent unauthenticated access."
        );
    }

    let db = Database::open_default()?;
    run_startup_maintenance(&db)?;
    if let Err(err) = db.promote_unsequenced_changes() {
        tracing::warn!(error = %err, "Failed to promote unsequenced sync changes on startup");
    }

    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
    let gc_db = db.clone();

    let state = ServerState {
        db,
        auth_token,
        loopback_only,
    };
    let app = build_router(state);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "LocalATS web server listening on http://{addr}");

    let cleanup_handle = tokio::spawn(async move {
        if *shutdown_rx.borrow() {
            return;
        }
        let startup_gc_db = gc_db.clone();
        let mut startup_gc_task = tokio::task::spawn_blocking(move || {
            run_startup_orphan_dotfile_gc();
            run_server_tombstone_gc(&startup_gc_db);
        });
        tokio::select! {
            res = &mut startup_gc_task => {
                if let Err(err) = res {
                    tracing::error!(error = %err, "Startup tombstone GC task failed");
                }
            }
            _ = shutdown_rx.changed() => {
                if let Err(err) = startup_gc_task.await {
                    tracing::error!(error = %err, "Startup tombstone GC task failed during shutdown");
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
                    let res = tokio::task::spawn_blocking(move || {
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
                    if let Err(ref err) = res {
                        tracing::error!(error = %err, "Periodic cleanup/GC task failed");
                    }
                    if should_run_tombstone_gc && res.is_ok() {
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
            tracing::warn!(
                timeout_secs = GRACEFUL_SHUTDOWN_TIMEOUT.as_secs(),
                "Graceful shutdown drain timed out; forcing exit."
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

fn is_orphan_tmp_dotfile(name: &str) -> bool {
    name.ends_with(".tmp") && (name.starts_with(".upload-") || name.starts_with(".backup-"))
}

fn cleanup_stale_orphan_dotfiles(dir: &std::path::Path, max_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let now = std::time::SystemTime::now();
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !is_orphan_tmp_dotfile(name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            // Never follow symlinks and never remove directories.
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age >= max_age && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn run_startup_orphan_dotfile_gc() {
    let mut total_removed = 0usize;
    match localats_core::services::resume::get_resume_storage_dir() {
        Ok(dir) => {
            total_removed += cleanup_stale_orphan_dotfiles(&dir, ORPHAN_DOTFILE_MAX_AGE);
        }
        Err(err) => {
            tracing::warn!(error = %err, "Startup orphan dotfile GC skipped resume dir");
        }
    }
    match localats_core::services::job_attachments::get_job_description_storage_dir() {
        Ok(dir) => {
            total_removed += cleanup_stale_orphan_dotfiles(&dir, ORPHAN_DOTFILE_MAX_AGE);
        }
        Err(err) => {
            tracing::warn!(error = %err, "Startup orphan dotfile GC skipped job description dir");
        }
    }
    if total_removed > 0 {
        tracing::info!(
            removed = total_removed,
            "Startup orphan dotfile GC complete"
        );
    }
}

fn run_server_tombstone_gc(db: &Database) {
    let resume_dir = match localats_core::services::resume::get_resume_storage_dir() {
        Ok(dir) => dir,
        Err(err) => {
            tracing::warn!(error = %err, "Tombstone GC skipped: failed to resolve resume storage dir");
            return;
        }
    };
    let att_dir = match localats_core::services::job_attachments::get_job_description_storage_dir()
    {
        Ok(dir) => dir,
        Err(err) => {
            tracing::warn!(error = %err, "Tombstone GC skipped: failed to resolve job attachment storage dir");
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
                tracing::warn!(
                    deleted = report.deleted_count,
                    failed = report.failed_count,
                    skipped = report.skipped_count,
                    bytes_freed = report.bytes_freed,
                    "Tombstone GC completed with errors"
                );
            } else if report.deleted_count > 0 {
                tracing::info!(
                    deleted = report.deleted_count,
                    failed = report.failed_count,
                    skipped = report.skipped_count,
                    bytes_freed = report.bytes_freed,
                    "Tombstone GC complete"
                );
            }
        }
        Err(err) => {
            tracing::error!(error = %err, "Tombstone GC failed");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_known_placeholder_tokens() {
        for placeholder in [
            "replace-with-a-strong-random-token",
            "REPLACE-WITH-A-STRONG-RANDOM-TOKEN",
            "replace-with-output-of-openssl-rand-hex-32",
            "changeme",
            "change-me",
            "replace-me",
            "your-token-here",
        ] {
            let err =
                validate_auth_token(placeholder).expect_err("placeholder token must be rejected");
            assert!(
                err.to_string().contains("placeholder"),
                "unexpected error for {placeholder}: {err}"
            );
        }
    }

    #[test]
    fn warns_on_short_token() {
        let warning = validate_auth_token("short-secret")
            .expect("short non-placeholder token should be allowed with warning")
            .expect("expected warning for short token");
        assert!(warning.contains("shorter than"));
    }

    #[test]
    fn accepts_strong_token_without_warning() {
        let result = validate_auth_token("0123456789abcdef0123456789abcdef")
            .expect("strong token should be accepted");
        assert!(result.is_none());
    }

    #[test]
    fn cleanup_stale_orphan_dotfiles_removes_only_old_matching_regular_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let stale_upload = dir.path().join(".upload-stale.tmp");
        let stale_backup = dir.path().join(".backup-stale.tmp");
        let other_tmp = dir.path().join("other.tmp");
        let other_dot = dir.path().join(".hidden");
        let dir_named_tmp = dir.path().join(".upload-dir.tmp");

        std::fs::write(&stale_upload, b"old upload").unwrap();
        std::fs::write(&stale_backup, b"old backup").unwrap();
        std::fs::write(&other_tmp, b"keep me").unwrap();
        std::fs::write(&other_dot, b"keep me").unwrap();
        std::fs::create_dir(&dir_named_tmp).unwrap();

        #[cfg(unix)]
        let symlink_path = {
            let target = dir.path().join("target.pdf");
            std::fs::write(&target, b"real file").unwrap();
            let link = dir.path().join(".upload-link.tmp");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            (link, target)
        };

        // Wait a tiny bit so stale files are older than the short threshold used below.
        std::thread::sleep(Duration::from_millis(30));

        // First test with max_age = 1h: nothing should be removed.
        assert_eq!(
            cleanup_stale_orphan_dotfiles(dir.path(), Duration::from_secs(3600)),
            0
        );
        assert!(stale_upload.exists());
        assert!(stale_backup.exists());

        let very_fresh = dir.path().join(".upload-very-fresh.tmp");
        std::fs::write(&very_fresh, b"just created").unwrap();

        let removed = cleanup_stale_orphan_dotfiles(dir.path(), Duration::from_millis(20));
        assert_eq!(removed, 2);
        assert!(!stale_upload.exists());
        assert!(!stale_backup.exists());
        assert!(very_fresh.exists());
        assert!(other_tmp.exists());
        assert!(other_dot.exists());
        assert!(dir_named_tmp.exists());

        #[cfg(unix)]
        {
            assert!(symlink_path.0.symlink_metadata().is_ok());
            assert!(symlink_path.1.exists());
        }
    }
}
