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
        let result = db.apply_sync_push(&body).map_err(|err| {
            let msg = format!("{err:#}");
            let msg_lower = msg.to_ascii_lowercase();
            if msg.contains("exceeds maximum allowed size") {
                ApiError {
                    status: StatusCode::PAYLOAD_TOO_LARGE,
                    message: msg,
                }
            } else if msg_lower.contains("empty primary key")
                || msg_lower.contains("sync_seq must be >= 0")
                || msg_lower.contains("pk mismatch")
                || msg_lower.contains("primary key mismatch")
            {
                ApiError::bad_request(msg)
            } else {
                map_db_err(err)
            }
        })?;
        // Promote any unsequenced local REST rows on the write/push path rather than on GET pull.
        db.promote_unsequenced_changes().map_err(map_db_err)?;
        Ok(result)
    })
    .await?;
    Ok(Json(res))
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;
    use localats_core::models::client::NewClient;
    use localats_core::models::sync::{SyncChange, SyncTable};

    fn test_state(db: Database) -> ServerState {
        ServerState {
            db,
            auth_token: None,
            loopback_only: false,
        }
    }

    fn new_client(name: &str) -> NewClient {
        NewClient {
            name: name.to_string(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        }
    }

    #[tokio::test]
    async fn pull_does_not_promote_unsequenced_changes() {
        let db = Database::open_in_memory().expect("in-memory db");
        let _client = db
            .create_client(&new_client("Acme Unsequenced"))
            .expect("create client");
        let status_before = db.get_sync_status().expect("status before");
        assert_eq!(status_before.server_seq, 0);

        let res = pull_sync_changes(
            State(test_state(db.clone())),
            Query(SyncPullQuery {
                since_seq: Some(0),
                limit: Some(50),
            }),
        )
        .await
        .expect("pull should succeed");
        assert_eq!(res.0.server_seq, 0);
        assert!(res.0.changes.is_empty());

        let status_after = db.get_sync_status().expect("status after");
        assert_eq!(status_after.server_seq, 0);
    }

    #[tokio::test]
    async fn push_promotes_unsequenced_changes_and_validates_empty_pk() {
        let db = Database::open_in_memory().expect("in-memory db");
        let _client = db
            .create_client(&new_client("Beta Unsequenced"))
            .expect("create client");

        // Empty push succeeds and promotes unsequenced local rows.
        let ok_res = push_sync_changes(
            State(test_state(db.clone())),
            Json(SyncPushRequest {
                device_id: Some("test-device".to_string()),
                changes: vec![],
            }),
        )
        .await
        .expect("empty push should succeed");
        assert_eq!(ok_res.0.accepted, 0);
        let status_after = db.get_sync_status().expect("status after push");
        assert!(status_after.server_seq > 0);

        // Empty primary key maps to 400 Bad Request.
        let mut payload = serde_json::Map::new();
        payload.insert(
            "name".to_string(),
            serde_json::Value::String("Invalid".to_string()),
        );
        let err = push_sync_changes(
            State(test_state(db.clone())),
            Json(SyncPushRequest {
                device_id: Some("test-device".to_string()),
                changes: vec![SyncChange {
                    table: SyncTable::Clients,
                    id: "".to_string(),
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                    deleted_at: None,
                    sync_seq: 0,
                    origin_device_id: None,
                    payload,
                }],
            }),
        )
        .await
        .expect_err("empty pk should fail");
        assert_eq!(err.status, StatusCode::BAD_REQUEST);

        // Negative sync_seq maps to 400 Bad Request.
        let mut payload = serde_json::Map::new();
        payload.insert(
            "id".to_string(),
            serde_json::Value::String("client-neg-seq".to_string()),
        );
        payload.insert(
            "name".to_string(),
            serde_json::Value::String("Invalid".to_string()),
        );
        let err = push_sync_changes(
            State(test_state(db.clone())),
            Json(SyncPushRequest {
                device_id: Some("test-device".to_string()),
                changes: vec![SyncChange {
                    table: SyncTable::Clients,
                    id: "client-neg-seq".to_string(),
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                    deleted_at: None,
                    sync_seq: -1,
                    origin_device_id: None,
                    payload,
                }],
            }),
        )
        .await
        .expect_err("negative sync_seq should fail");
        assert_eq!(err.status, StatusCode::BAD_REQUEST);

        // PK mismatch maps to 400 Bad Request.
        let mut payload = serde_json::Map::new();
        payload.insert(
            "id".to_string(),
            serde_json::Value::String("different-id".to_string()),
        );
        payload.insert(
            "name".to_string(),
            serde_json::Value::String("Invalid".to_string()),
        );
        let err = push_sync_changes(
            State(test_state(db)),
            Json(SyncPushRequest {
                device_id: Some("test-device".to_string()),
                changes: vec![SyncChange {
                    table: SyncTable::Clients,
                    id: "client-pk-mismatch".to_string(),
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                    deleted_at: None,
                    sync_seq: 0,
                    origin_device_id: None,
                    payload,
                }],
            }),
        )
        .await
        .expect_err("pk mismatch should fail");
        assert_eq!(err.status, StatusCode::BAD_REQUEST);
    }
}
