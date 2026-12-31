mod common;
mod routes;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};

use localats_core::services::storage::MAX_STORAGE_UPLOAD_BYTES;

pub use common::ServerState;
use common::{
    host_guard, security_guard, trust_proxy_from_env, AuthRateLimiter, SecurityGuardState,
    DEFAULT_REQUEST_TIMEOUT, UPLOAD_REQUEST_TIMEOUT,
};
use routes::{assets, calendar, candidates, clients, jobs, resumes, storage, sync};

async fn api_not_found() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({ "error": "API endpoint not found" })),
    )
}

/// Build the Axum router with all `/api/*` endpoints and embedded static SPA fallback.
pub fn build_router(state: ServerState) -> Router {
    let api_routes = Router::new()
        .route("/overview", get(assets::get_overview_data))
        .route(
            "/clients",
            get(clients::list_clients).post(clients::create_client),
        )
        .route("/clients/archived", get(clients::list_archived_clients))
        .route(
            "/clients/{id}",
            put(clients::update_client).delete(clients::delete_client),
        )
        .route(
            "/clients/{id}/notes",
            get(clients::list_client_notes).post(clients::add_client_note),
        )
        .route(
            "/client-notes/{id}",
            patch(clients::update_client_note).delete(clients::delete_client_note),
        )
        .route("/jobs", get(jobs::list_jobs).post(jobs::create_job))
        .route("/jobs/archived", get(jobs::list_archived_jobs))
        .route("/jobs/{id}", put(jobs::update_job).delete(jobs::delete_job))
        .route("/jobs/{id}/board", get(jobs::get_job_board))
        .route("/jobs/{id}/pipeline", put(jobs::update_job_pipeline))
        .route(
            "/jobs/{id}/notes",
            get(jobs::list_job_notes).post(jobs::add_job_note),
        )
        .route(
            "/jobs/{id}/attachments",
            get(jobs::list_job_attachments)
                .post(jobs::upload_job_attachments)
                .layer(DefaultBodyLimit::max(resumes::MAX_UPLOAD_BODY_BYTES)),
        )
        .route(
            "/job-notes/{id}",
            patch(jobs::update_job_note).delete(jobs::delete_job_note),
        )
        .route("/job-attachments/{id}", delete(jobs::delete_job_attachment))
        .route(
            "/job-attachments/{id}/file",
            get(jobs::serve_job_attachment_file),
        )
        .route("/applications", post(candidates::submit_candidate_to_job))
        .route(
            "/applications/{id}",
            delete(candidates::delete_job_application),
        )
        .route(
            "/applications/{id}/move",
            post(candidates::move_candidate_stage),
        )
        .route(
            "/applications/{id}/rating",
            patch(candidates::update_application_rating),
        )
        .route(
            "/applications/{id}/status",
            patch(candidates::update_application_status),
        )
        .route(
            "/candidates",
            get(candidates::list_candidates).post(candidates::create_candidate),
        )
        .route("/candidates/search", get(candidates::search_candidates))
        .route(
            "/candidates/{id}",
            get(candidates::get_candidate_details)
                .put(candidates::update_candidate)
                .delete(candidates::delete_candidate),
        )
        .route("/candidates/{id}/notes", post(candidates::add_note))
        .route(
            "/candidates/retag",
            post(candidates::retag_all_candidates_handler),
        )
        .route(
            "/notes/{id}",
            patch(candidates::update_note).delete(candidates::delete_note),
        )
        .route("/talent-pool", get(candidates::query_talent_pool))
        .route(
            "/sources",
            get(candidates::list_sources).post(candidates::create_source),
        )
        .route(
            "/sources/{id}",
            patch(candidates::update_source).delete(candidates::delete_source),
        )
        .route(
            "/tags",
            get(candidates::list_tags).post(candidates::create_tag),
        )
        .route(
            "/tags/{id}",
            patch(candidates::update_tag).delete(candidates::delete_tag),
        )
        .route("/resumes/{id}", delete(resumes::delete_candidate_resume))
        .route(
            "/resumes/ingest",
            post(resumes::ingest_resumes_multipart)
                .layer(DefaultBodyLimit::max(resumes::MAX_UPLOAD_BODY_BYTES)),
        )
        .route(
            "/resumes/preview",
            post(resumes::preview_ingest_resumes_multipart)
                .layer(DefaultBodyLimit::max(resumes::MAX_UPLOAD_BODY_BYTES)),
        )
        .route("/resumes/commit", post(resumes::commit_ingest_resumes))
        .route(
            "/resumes/reparse",
            post(resumes::reparse_staged_resume_handler),
        )
        .route(
            "/candidates/{id}/resumes/{resume_id}",
            put(resumes::update_candidate_resume_text_handler),
        )
        .route(
            "/candidates/{id}/resumes/{resume_id}/reparse",
            post(resumes::reparse_candidate_resume_handler),
        )
        .route("/resumes/{id}/file", get(resumes::serve_resume_file))
        .route(
            "/settings/ocr",
            get(resumes::get_ocr_engine).put(resumes::set_ocr_engine),
        )
        .route(
            "/calendar-events",
            get(calendar::list_calendar_events_handler)
                .post(calendar::create_calendar_event_handler),
        )
        .route(
            "/calendar-events/{id}",
            patch(calendar::update_calendar_event_handler)
                .delete(calendar::delete_calendar_event_handler),
        )
        .route(
            "/calendar-events/{id}/notes",
            get(calendar::list_event_notes_handler).post(calendar::add_event_note_handler),
        )
        .route(
            "/event-notes/{id}",
            patch(calendar::update_event_note_handler).delete(calendar::delete_event_note_handler),
        )
        .route("/sync/status", get(sync::get_sync_status))
        .route("/sync/pull", get(sync::pull_sync_changes))
        .route(
            "/sync/push",
            post(sync::push_sync_changes)
                .layer(DefaultBodyLimit::max(sync::MAX_SYNC_PUSH_BODY_BYTES)),
        )
        .route("/storage/items", get(storage::list_storage_items))
        .route("/storage/summary", get(storage::get_storage_summary))
        .route("/storage/files/audit", get(storage::audit_storage_files))
        .route(
            "/storage/files/orphans/cleanup",
            post(storage::cleanup_storage_orphans),
        )
        .route(
            "/storage/files/{kind}/{id}",
            put(storage::upload_storage_file)
                .layer(DefaultBodyLimit::max(
                    MAX_STORAGE_UPLOAD_BYTES + 1024 * 1024,
                ))
                .get(storage::download_storage_file)
                .delete(storage::delete_storage_file),
        )
        .fallback(api_not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            promote_after_mutation,
        ))
        .layer(middleware::from_fn_with_state(
            SecurityGuardState {
                server: state.clone(),
                auth_limiter: Arc::new(AuthRateLimiter::new()),
                request_timeout: DEFAULT_REQUEST_TIMEOUT,
                upload_request_timeout: UPLOAD_REQUEST_TIMEOUT,
                trust_proxy: trust_proxy_from_env(),
            },
            security_guard,
        ));

    Router::new()
        .route("/api/health", get(assets::health))
        .nest("/api", api_routes)
        .fallback(assets::serve_spa)
        .layer(middleware::from_fn_with_state(state.clone(), host_guard))
        .with_state(state)
}

async fn promote_after_mutation(
    axum::extract::State(state): axum::extract::State<ServerState>,
    req: axum::extract::Request,
    next: middleware::Next,
) -> axum::response::Response {
    let method = req.method().clone();
    let is_mutation = matches!(
        method,
        axum::http::Method::POST
            | axum::http::Method::PUT
            | axum::http::Method::PATCH
            | axum::http::Method::DELETE
    );
    let is_sync_route = req.uri().path().starts_with("/sync");
    let res = next.run(req).await;
    if is_mutation && !is_sync_route && res.status().is_success() {
        if let Err(err) = common::run_blocking(&state.db, |db| {
            if let Err(err) = db.promote_unsequenced_changes() {
                tracing::warn!(
                    error = %err,
                    "Failed to promote unsequenced sync changes after mutation"
                );
            }
            Ok(())
        })
        .await
        {
            tracing::warn!(
                status = %err.status,
                error = %err.message,
                "Failed to promote unsequenced sync changes after mutation"
            );
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request};
    use localats_core::db::Database;
    use tower::ServiceExt;

    #[tokio::test]
    async fn health_bypasses_auth_while_other_api_routes_require_it() {
        let state = ServerState {
            db: Database::open_in_memory().expect("in-memory db"),
            auth_token: Some("strong-test-token-0123456789".to_string()),
            loopback_only: false,
        };
        let app = build_router(state);

        let health_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health_res.status(), StatusCode::OK);

        let protected_res = app
            .oneshot(
                Request::builder()
                    .uri("/api/overview")
                    .header(header::HOST, "example.com")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(protected_res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn health_still_enforces_loopback_host_guard() {
        let state = ServerState {
            db: Database::open_in_memory().expect("in-memory db"),
            auth_token: None,
            loopback_only: true,
        };
        let app = build_router(state);

        let bad_host = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .header(header::HOST, "evil.example.com")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_host.status(), StatusCode::FORBIDDEN);

        let good_host = app
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .header(header::HOST, "127.0.0.1:3000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(good_host.status(), StatusCode::OK);
    }
}
