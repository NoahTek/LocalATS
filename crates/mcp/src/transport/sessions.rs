use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rmcp::model::{ClientJsonRpcMessage, ServerJsonRpcMessage};
use rmcp::transport::streamable_http_server::session::local::{
    LocalSessionManager, LocalSessionManagerError,
};
use rmcp::transport::streamable_http_server::session::{
    EventStore, EventStream, RestoreOutcome, SessionId, SessionManager,
};

use super::{MAX_SESSIONS_PER_IP, SESSION_EVICT_INTERVAL};

tokio::task_local! {
    pub(super) static CURRENT_PEER_KEY: String;
}

#[derive(Debug)]
struct SessionMeta {
    last_seen: Instant,
    peer_key: String,
}

#[derive(Debug)]
struct SessionTracker {
    sessions: HashMap<SessionId, SessionMeta>,
    pending_by_peer: HashMap<String, usize>,
    pending_creates: usize,
}

#[derive(Debug)]
pub(super) enum BoundedSessionError {
    MaxSessionsReached(usize),
    MaxSessionsPerIpReached(usize),
    Inner(LocalSessionManagerError),
}

impl std::fmt::Display for BoundedSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MaxSessionsReached(max) => {
                write!(f, "Maximum active MCP HTTP sessions reached ({max})")
            }
            Self::MaxSessionsPerIpReached(max) => {
                write!(
                    f,
                    "Maximum active MCP HTTP sessions per client IP reached ({max})"
                )
            }
            Self::Inner(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for BoundedSessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::MaxSessionsReached(_) | Self::MaxSessionsPerIpReached(_) => None,
            Self::Inner(err) => Some(err),
        }
    }
}

impl From<LocalSessionManagerError> for BoundedSessionError {
    fn from(err: LocalSessionManagerError) -> Self {
        Self::Inner(err)
    }
}

struct PendingSlotGuard<'a> {
    tracker: &'a Mutex<SessionTracker>,
    peer_key: String,
    active: bool,
}

impl<'a> PendingSlotGuard<'a> {
    fn new(tracker: &'a Mutex<SessionTracker>, peer_key: String) -> Self {
        Self {
            tracker,
            peer_key,
            active: true,
        }
    }

    fn complete(mut self, id: &SessionId) {
        let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        guard.pending_creates = guard.pending_creates.saturating_sub(1);
        decrement_peer_pending(&mut guard.pending_by_peer, &self.peer_key);
        guard.sessions.insert(
            id.clone(),
            SessionMeta {
                last_seen: Instant::now(),
                peer_key: std::mem::take(&mut self.peer_key),
            },
        );
        self.active = false;
    }
}

impl Drop for PendingSlotGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            guard.pending_creates = guard.pending_creates.saturating_sub(1);
            decrement_peer_pending(&mut guard.pending_by_peer, &self.peer_key);
        }
    }
}

fn decrement_peer_pending(pending_by_peer: &mut HashMap<String, usize>, peer_key: &str) {
    if let Some(count) = pending_by_peer.get_mut(peer_key) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            pending_by_peer.remove(peer_key);
        }
    }
}

fn current_peer_key() -> String {
    CURRENT_PEER_KEY
        .try_with(Clone::clone)
        .unwrap_or_else(|_| "unknown".to_string())
}

pub(super) struct BoundedSessionManager {
    inner: LocalSessionManager,
    tracker: Mutex<SessionTracker>,
    max_sessions: usize,
    max_sessions_per_ip: usize,
    idle_timeout: Duration,
}

impl BoundedSessionManager {
    pub(super) fn new(max_sessions: usize, idle_timeout: Duration, init_timeout: Duration) -> Self {
        Self::with_per_ip_limit(
            max_sessions,
            MAX_SESSIONS_PER_IP,
            idle_timeout,
            init_timeout,
        )
    }

    pub(super) fn with_per_ip_limit(
        max_sessions: usize,
        max_sessions_per_ip: usize,
        idle_timeout: Duration,
        init_timeout: Duration,
    ) -> Self {
        let mut inner = LocalSessionManager::default();
        inner.session_config.keep_alive = Some(idle_timeout);
        inner.session_config.init_timeout = Some(init_timeout);
        Self {
            inner,
            tracker: Mutex::new(SessionTracker {
                sessions: HashMap::new(),
                pending_by_peer: HashMap::new(),
                pending_creates: 0,
            }),
            max_sessions,
            max_sessions_per_ip: max_sessions_per_ip.max(1),
            idle_timeout,
        }
    }

    fn touch(&self, id: &SessionId) {
        let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(meta) = guard.sessions.get_mut(id) {
            meta.last_seen = Instant::now();
        }
    }

    fn remove_tracked(&self, id: &SessionId) {
        let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        guard.sessions.remove(id);
    }

    #[cfg(test)]
    pub(super) fn session_count(&self) -> usize {
        let guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        guard.sessions.len()
    }

    async fn evict_expired(&self) {
        let now = Instant::now();
        let expired: Vec<SessionId> = {
            let active_sessions = self.inner.sessions.read().await;
            let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .sessions
                .retain(|id, _| active_sessions.contains_key(id));
            let mut to_evict = Vec::new();
            guard.sessions.retain(|id, meta| {
                if now.duration_since(meta.last_seen) >= self.idle_timeout {
                    to_evict.push(id.clone());
                    false
                } else {
                    true
                }
            });
            to_evict
        };

        for id in expired {
            if let Err(err) = self.inner.close_session(&id).await {
                tracing::debug!(%id, %err, "Failed to close expired HTTP MCP session");
            }
        }
    }

    pub(super) async fn check_capacity(&self, peer_key: &str) -> Result<(), BoundedSessionError> {
        self.evict_expired().await;
        let guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        if guard.sessions.len().saturating_add(guard.pending_creates) >= self.max_sessions {
            return Err(BoundedSessionError::MaxSessionsReached(self.max_sessions));
        }
        let active_for_peer = guard
            .sessions
            .values()
            .filter(|meta| meta.peer_key == peer_key)
            .count();
        let pending_for_peer = guard.pending_by_peer.get(peer_key).copied().unwrap_or(0);
        if active_for_peer.saturating_add(pending_for_peer) >= self.max_sessions_per_ip {
            return Err(BoundedSessionError::MaxSessionsPerIpReached(
                self.max_sessions_per_ip,
            ));
        }
        Ok(())
    }

    async fn reserve_slot(
        &self,
        peer_key: &str,
    ) -> Result<PendingSlotGuard<'_>, BoundedSessionError> {
        self.evict_expired().await;
        let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        if guard.sessions.len().saturating_add(guard.pending_creates) >= self.max_sessions {
            return Err(BoundedSessionError::MaxSessionsReached(self.max_sessions));
        }
        let active_for_peer = guard
            .sessions
            .values()
            .filter(|meta| meta.peer_key == peer_key)
            .count();
        let pending_for_peer = guard.pending_by_peer.get(peer_key).copied().unwrap_or(0);
        if active_for_peer.saturating_add(pending_for_peer) >= self.max_sessions_per_ip {
            return Err(BoundedSessionError::MaxSessionsPerIpReached(
                self.max_sessions_per_ip,
            ));
        }
        guard.pending_creates = guard.pending_creates.saturating_add(1);
        *guard
            .pending_by_peer
            .entry(peer_key.to_string())
            .or_insert(0) += 1;
        Ok(PendingSlotGuard::new(&self.tracker, peer_key.to_string()))
    }
}

impl SessionManager for BoundedSessionManager {
    type Error = BoundedSessionError;
    type Transport = <LocalSessionManager as SessionManager>::Transport;

    async fn create_session(&self) -> Result<(SessionId, Self::Transport), Self::Error> {
        let peer_key = current_peer_key();
        let slot = self.reserve_slot(&peer_key).await?;
        let (id, transport) = self.inner.create_session().await?;
        slot.complete(&id);
        Ok((id, transport))
    }

    async fn initialize_session(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<ServerJsonRpcMessage, Self::Error> {
        self.touch(id);
        Ok(self.inner.initialize_session(id, message).await?)
    }

    async fn has_session(&self, id: &SessionId) -> Result<bool, Self::Error> {
        let exists = self.inner.has_session(id).await?;
        if exists {
            self.touch(id);
        } else {
            self.remove_tracked(id);
        }
        Ok(exists)
    }

    async fn close_session(&self, id: &SessionId) -> Result<(), Self::Error> {
        self.remove_tracked(id);
        Ok(self.inner.close_session(id).await?)
    }

    #[allow(refining_impl_trait)]
    async fn create_stream(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<EventStream, Self::Error> {
        self.touch(id);
        let stream = self.inner.create_stream(id, message).await?;
        Ok(Box::pin(stream))
    }

    async fn accept_message(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<(), Self::Error> {
        self.touch(id);
        Ok(self.inner.accept_message(id, message).await?)
    }

    #[allow(refining_impl_trait)]
    async fn create_standalone_stream(&self, id: &SessionId) -> Result<EventStream, Self::Error> {
        self.touch(id);
        let stream = self.inner.create_standalone_stream(id).await?;
        Ok(Box::pin(stream))
    }

    #[allow(refining_impl_trait)]
    async fn resume(
        &self,
        id: &SessionId,
        last_event_id: String,
    ) -> Result<EventStream, Self::Error> {
        self.touch(id);
        let stream = self.inner.resume(id, last_event_id).await?;
        Ok(Box::pin(stream))
    }

    async fn restore_session(
        &self,
        id: SessionId,
    ) -> Result<RestoreOutcome<Self::Transport>, Self::Error> {
        if self.inner.has_session(&id).await? {
            self.touch(&id);
            return Ok(RestoreOutcome::AlreadyPresent);
        }
        let peer_key = current_peer_key();
        let slot = self.reserve_slot(&peer_key).await?;
        let outcome = self.inner.restore_session(id.clone()).await?;
        match outcome {
            RestoreOutcome::Restored(_) | RestoreOutcome::AlreadyPresent => slot.complete(&id),
            RestoreOutcome::NotSupported | _ => drop(slot),
        }
        Ok(outcome)
    }

    fn event_store(&self) -> Option<Arc<dyn EventStore>> {
        self.inner.event_store()
    }
}

pub(super) fn spawn_session_eviction_task(session_manager: &Arc<BoundedSessionManager>) {
    let weak = Arc::downgrade(session_manager);
    let interval_dur =
        SESSION_EVICT_INTERVAL.min(session_manager.idle_timeout.max(Duration::from_millis(10)));
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval_dur);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Skip immediate initial tick.
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let Some(manager) = weak.upgrade() else {
                break;
            };
            manager.evict_expired().await;
        }
    });
}
