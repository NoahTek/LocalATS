pub mod client;
pub mod config;
pub mod worker;

use serde::{Deserialize, Serialize};

/// Current desktop-to-server synchronization connection state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncConnectionState {
    #[default]
    Offline,
    ConnectedSyncing,
    Synced,
    Error,
}

/// Snapshot emitted to the frontend over the `"sync:status"` event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRuntimeStatus {
    pub state: SyncConnectionState,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
    pub pending_changes: usize,
    pub pending_uploads: usize,
    pub server_seq: i64,
    #[serde(default)]
    pub last_conflict_count: usize,
}
