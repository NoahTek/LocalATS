use localats_core::db::Database;

use crate::error::McpAppError;

/// Shared state for the LocalATS MCP server.
#[derive(Clone)]
pub struct McpState {
    pub db: Database,
    pub read_only: bool,
}

impl McpState {
    pub fn new(db: Database, read_only: bool) -> Self {
        Self { db, read_only }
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
