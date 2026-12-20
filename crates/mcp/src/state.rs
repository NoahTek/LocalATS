use std::path::PathBuf;

use localats_core::db::Database;

use crate::error::McpAppError;

/// Shared state for the LocalATS MCP server.
#[derive(Clone)]
pub struct McpState {
    pub db: Database,
    pub read_only: bool,
    pub ingest_roots: Vec<PathBuf>,
    pub require_ingest_roots: bool,
}

impl McpState {
    pub fn new(db: Database, read_only: bool) -> Self {
        Self {
            db,
            read_only,
            ingest_roots: Vec::new(),
            require_ingest_roots: false,
        }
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
            return Err(McpAppError::validation(
                "Ingest path must not be empty.",
            ));
        }
        if trimmed.contains('\0') {
            return Err(McpAppError::validation(
                "Ingest path must not contain null bytes.",
            ));
        }

        if self.ingest_roots.is_empty() {
            if self.require_ingest_roots {
                return Err(McpAppError::validation(
                    "Resume ingestion over HTTP transport is disabled because no --ingest-root (or LOCALATS_INGEST_ROOTS) is configured.",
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

        let canonical_path = std::fs::canonicalize(trimmed).map_err(|_| {
            McpAppError::validation(format!(
                "Ingest path '{trimmed}' does not exist or is not accessible."
            ))
        })?;

        if canonical_roots
            .iter()
            .any(|root| canonical_path.starts_with(root))
        {
            Ok(canonical_path)
        } else {
            Err(McpAppError::validation(format!(
                "Ingest path '{trimmed}' is outside the allowed --ingest-root directories."
            )))
        }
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
}
