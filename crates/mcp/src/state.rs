use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use localats_core::db::Database;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::McpAppError;

/// Maximum number of concurrent heavy MCP tool operations (ingestion, reparsing, bulk retagging).
pub const MAX_CONCURRENT_HEAVY_WORK: usize = 2;

/// Maximum duration to wait for a heavy-work permit before returning a busy error.
pub const HEAVY_WORK_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(30);

/// Shared state for the LocalATS MCP server.
#[derive(Clone)]
pub struct McpState {
    pub db: Database,
    pub read_only: bool,
    pub ingest_roots: Vec<PathBuf>,
    pub require_ingest_roots: bool,
    heavy_work_semaphore: Arc<Semaphore>,
    heavy_work_acquire_timeout: Duration,
}

impl McpState {
    /// Create a new `McpState`.
    ///
    /// Note: `require_ingest_roots` defaults to `false` here for direct programmatic
    /// and unit-test callers. The `localats-mcp` CLI enables `require_ingest_roots`
    /// by default for both HTTP and stdio modes (unless `--allow-any-ingest-root` is
    /// explicitly passed in stdio mode), and `build_http_router*` always enforces it.
    pub fn new(db: Database, read_only: bool) -> Self {
        Self {
            db,
            read_only,
            ingest_roots: Vec::new(),
            require_ingest_roots: false,
            heavy_work_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_HEAVY_WORK)),
            heavy_work_acquire_timeout: HEAVY_WORK_ACQUIRE_TIMEOUT,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_heavy_work_acquire_timeout(mut self, timeout: Duration) -> Self {
        self.heavy_work_acquire_timeout = timeout;
        self
    }

    /// Configure allowed root directories for resume ingestion.
    pub fn with_ingest_roots(mut self, roots: Vec<PathBuf>) -> Self {
        self.ingest_roots = roots
            .into_iter()
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        self
    }

    /// Require at least one configured `--ingest-root` before permitting resume ingestion.
    pub fn with_require_ingest_roots(mut self, require: bool) -> Self {
        self.require_ingest_roots = require;
        self
    }

    /// Validate and (when ingest roots are configured) canonicalize a caller-supplied
    /// resume ingestion path, ensuring it stays confined inside one of `self.ingest_roots`.
    ///
    /// Symlinks that resolve outside the configured root(s) are rejected.
    pub fn resolve_allowed_ingest_path(&self, raw: &str) -> Result<PathBuf, McpAppError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(McpAppError::validation("Ingest path must not be empty."));
        }
        if trimmed.contains('\0') {
            return Err(McpAppError::validation(
                "Ingest path must not contain null bytes.",
            ));
        }

        if self.ingest_roots.is_empty() {
            if self.require_ingest_roots {
                return Err(McpAppError::validation(
                    "Resume ingestion is disabled because no --ingest-root (or LOCALATS_INGEST_ROOTS) is configured. Configure --ingest-root (or pass --allow-any-ingest-root in stdio mode) to enable it.",
                ));
            }
            return Ok(PathBuf::from(trimmed));
        }

        let canonical_roots: Vec<PathBuf> = self
            .ingest_roots
            .iter()
            .filter_map(|root| std::fs::canonicalize(root).ok())
            .collect();

        if canonical_roots.is_empty() {
            return Err(McpAppError::validation(
                "None of the configured --ingest-root directories exist or are accessible.",
            ));
        }

        let denied = || {
            McpAppError::validation(format!(
                "Ingest path '{trimmed}' is not accessible within the allowed --ingest-root directories."
            ))
        };

        let canonical_path = std::fs::canonicalize(trimmed).map_err(|_| denied())?;

        if !canonical_roots
            .iter()
            .any(|root| canonical_path.starts_with(root))
        {
            return Err(denied());
        }

        // Verify without following symlinks that the canonicalized target is a regular file,
        // then re-canonicalize to narrow the TOCTOU window against concurrent path replacement.
        let meta = std::fs::symlink_metadata(&canonical_path).map_err(|_| denied())?;
        if !meta.file_type().is_file() {
            return Err(denied());
        }

        let re_canonical = std::fs::canonicalize(&canonical_path).map_err(|_| denied())?;
        if re_canonical != canonical_path
            || !canonical_roots
                .iter()
                .any(|root| re_canonical.starts_with(root))
        {
            return Err(denied());
        }

        Ok(re_canonical)
    }

    /// Guard for mutating tool handlers.
    pub fn ensure_writable(&self) -> Result<(), McpAppError> {
        if self.read_only {
            return Err(McpAppError::read_only(
                "Server is running in read-only mode (--read-only); write operations are disabled.",
            ));
        }
        Ok(())
    }

    /// Acquire a concurrency permit for expensive tool operations (ingestion, reparsing,
    /// bulk retagging) so slow jobs cannot starve lightweight reads or protocol requests.
    pub async fn acquire_heavy_work_permit(&self) -> Result<OwnedSemaphorePermit, McpAppError> {
        match tokio::time::timeout(
            self.heavy_work_acquire_timeout,
            self.heavy_work_semaphore.clone().acquire_owned(),
        )
        .await
        {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) => Err(McpAppError::internal(
                "Heavy-work concurrency limiter is unavailable.",
            )),
            Err(_) => Err(McpAppError::validation(
                "Server is busy processing other heavy operations; please retry shortly.",
            )),
        }
    }

    /// Offload synchronous SQLite / filesystem work onto Tokio's blocking thread pool.
    pub async fn run_blocking<F, T>(&self, f: F) -> Result<T, McpAppError>
    where
        F: FnOnce(Database) -> Result<T, McpAppError> + Send + 'static,
        T: Send + 'static,
    {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || f(db))
            .await
            .map_err(|e| McpAppError::internal(format!("Blocking task failed: {e}")))?
    }

    /// Acquire a heavy-work permit and move it into the blocking closure so it remains held
    /// until the blocking task completes, even if the awaiting future times out or is dropped.
    pub async fn run_heavy_blocking<F, T>(&self, f: F) -> Result<T, McpAppError>
    where
        F: FnOnce(Database) -> Result<T, McpAppError> + Send + 'static,
        T: Send + 'static,
    {
        let permit = self.acquire_heavy_work_permit().await?;
        self.run_blocking(move |db| {
            let _permit = permit;
            f(db)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "localats_mcp_state_{label}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn resolve_allowed_ingest_path_requires_roots_when_enabled() {
        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false).with_require_ingest_roots(true);
        let err = state
            .resolve_allowed_ingest_path("/tmp/resume.pdf")
            .expect_err("should reject without ingest root");
        let msg = err.to_string();
        assert!(msg.contains("--ingest-root"), "unexpected error: {msg}");
        assert!(
            msg.contains("--allow-any-ingest-root"),
            "unexpected error: {msg}"
        );
    }

    #[test]
    fn resolve_allowed_ingest_path_has_uniform_error_for_outside_and_missing() {
        let base = unique_temp_dir("oracle");
        let allowed = base.join("allowed");
        let outside = base.join("outside.txt");
        let missing = base.join("missing.txt");
        let inside = allowed.join("resume.txt");
        std::fs::create_dir_all(&allowed).expect("create allowed");
        std::fs::write(&outside, "secret").expect("write outside");
        std::fs::write(&inside, "resume").expect("write inside");

        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false)
            .with_ingest_roots(vec![allowed.clone()])
            .with_require_ingest_roots(true);

        // Allowed path succeeds.
        assert!(state
            .resolve_allowed_ingest_path(inside.to_str().unwrap())
            .is_ok());

        // Existing outside file and missing file return the exact same error message
        // (aside from echoing the caller-supplied path itself).
        let outside_err = state
            .resolve_allowed_ingest_path(outside.to_str().unwrap())
            .expect_err("outside path must fail")
            .to_string()
            .replace(outside.to_str().unwrap(), "<PATH>");
        let missing_err = state
            .resolve_allowed_ingest_path(missing.to_str().unwrap())
            .expect_err("missing path must fail")
            .to_string()
            .replace(missing.to_str().unwrap(), "<PATH>");
        assert_eq!(outside_err, missing_err);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn resolve_allowed_ingest_path_rejects_directories_and_outside_symlinks() {
        let base = unique_temp_dir("regular_file");
        let allowed = base.join("allowed");
        let subdir = allowed.join("subdir");
        let outside = base.join("outside.txt");
        let inside = allowed.join("resume.txt");
        std::fs::create_dir_all(&subdir).expect("create subdir");
        std::fs::write(&outside, "secret").expect("write outside");
        std::fs::write(&inside, "resume").expect("write inside");

        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false)
            .with_ingest_roots(vec![allowed.clone()])
            .with_require_ingest_roots(true);

        // Directories inside an allowed root must be rejected.
        assert!(state
            .resolve_allowed_ingest_path(subdir.to_str().unwrap())
            .is_err());

        #[cfg(unix)]
        {
            let link_out = allowed.join("escape_link.txt");
            let link_in = allowed.join("inside_link.txt");
            std::os::unix::fs::symlink(&outside, &link_out).expect("symlink outside");
            std::os::unix::fs::symlink(&inside, &link_in).expect("symlink inside");

            assert!(state
                .resolve_allowed_ingest_path(link_out.to_str().unwrap())
                .is_err());
            assert_eq!(
                state
                    .resolve_allowed_ingest_path(link_in.to_str().unwrap())
                    .expect("symlink to inside file should resolve"),
                std::fs::canonicalize(&inside).expect("canonical inside")
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn run_heavy_blocking_holds_permit_after_future_is_dropped() {
        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false);
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();

        let state_for_task = state.clone();
        let res = tokio::time::timeout(
            Duration::from_millis(20),
            state_for_task.run_heavy_blocking(move |_db| {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
                let _ = done_tx.send(());
                Ok(())
            }),
        )
        .await;

        assert!(res.is_err(), "outer future should time out");
        started_rx.await.expect("blocking task should start");
        assert_eq!(
            state.heavy_work_semaphore.available_permits(),
            MAX_CONCURRENT_HEAVY_WORK - 1,
            "permit must stay held while blocking task is still running"
        );

        release_tx.send(()).expect("release blocking task");
        done_rx.await.expect("blocking task should finish");

        // Permit is dropped right after the closure returns on the blocking thread.
        tokio::time::timeout(Duration::from_secs(2), async {
            while state.heavy_work_semaphore.available_permits() != MAX_CONCURRENT_HEAVY_WORK {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("permit should be released once blocking task finishes");
    }
}
