use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use localats_core::models::sync::{
    SyncPullResponse, SyncPushRequest, SyncPushResult, SyncStatusInfo, MAX_PUSH_CHANGES,
};
use serde::Deserialize;

use crate::common::{map_db_err, run_blocking, ApiError, ServerState};

pub(crate) const MAX_SYNC_PUSH_BODY_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_PULL_LIMIT: usize = 200;
const MAX_PULL_LIMIT: usize = 1000;

#[derive(Deserialize)]
pub(crate) struct SyncPullQuery {
    since_seq: Option<i64>,
    limit: Option<usize>,
}

pub(crate) async fn get_sync_status(
    State(state): State<ServerState>,
) -> Result<Json<SyncStatusInfo>, ApiError> {
    let status = run_blocking(&state.db, |db| db.get_sync_status().map_err(map_db_err)).await?;
    Ok(Json(status))
}

pub(crate) async fn pull_sync_changes(
    State(state): State<ServerState>,
    Query(query): Query<SyncPullQuery>,
) -> Result<Json<SyncPullResponse>, ApiError> {
    let since_seq = query.since_seq.unwrap_or(0).max(0);
    let limit = match query.limit {
        None | Some(0) => DEFAULT_PULL_LIMIT,
        Some(n) => n.min(MAX_PULL_LIMIT),
    };
    let res = run_blocking(&state.db, move |db| {
        db.promote_unsequenced_changes().map_err(map_db_err)?;
        db.pull_sync_changes(since_seq, limit).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn push_sync_changes(
    State(state): State<ServerState>,
    Json(body): Json<SyncPushRequest>,
) -> Result<Json<SyncPushResult>, ApiError> {
    if body.changes.len() > MAX_PUSH_CHANGES {
        return Err(ApiError {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            message: format!(
                "Sync push batch exceeds maximum allowed size of {} changes (got {})",
                MAX_PUSH_CHANGES,
                body.changes.len()
            ),
        });
    }
    let res = run_blocking(&state.db, move |db| {
        db.apply_sync_push(&body).map_err(|err| {
            let msg = err.to_string();
            if msg.contains("exceeds maximum allowed size") {
                ApiError {
                    status: StatusCode::PAYLOAD_TOO_LARGE,
                    message: msg,
                }
            } else {
                map_db_err(err)
            }
        })
    })
    .await?;
    Ok(Json(res))
}
