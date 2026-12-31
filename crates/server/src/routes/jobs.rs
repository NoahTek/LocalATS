use std::path::{Path, PathBuf};

use axum::extract::{Multipart, Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use localats_core::db::now_sync_timestamp;
use localats_core::models::{
    Job, JobAttachment, JobNote, NewJob, PipelineStage, UpdateJob, UpdateJobPipeline,
};
use localats_core::services::ats::{self, JobBoardData};
use localats_core::services::job_attachments;
use localats_core::services::storage::{compute_file_sha256, resolve_stored_blob_path, FileKind};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::common::{
    acquire_heavy_work_permit, ensure_dir_staging_quota, map_db_err,
    mark_file_server_stored_with_retry, paginate_vec, resolve_pagination, run_blocking,
    serve_managed_file, ApiError, ClientJobNoteBody, ServerState, TempDirGuard, DEFAULT_LIST_LIMIT,
    MAX_LIST_LIMIT, MAX_STAGING_TOTAL_BYTES, MAX_STAGING_TOTAL_FILES,
};

const MAX_JOB_UPLOAD_FILES: usize = 50;
const MAX_JOB_MULTIPART_FIELDS: usize = 100;

#[derive(Deserialize)]
pub(crate) struct ListJobsQuery {
    client_id: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

pub(crate) async fn list_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let (limit, offset) = resolve_pagination(
        query.limit,
        query.offset,
        DEFAULT_LIST_LIMIT,
        MAX_LIST_LIMIT,
    );
    let res = run_blocking(&state.db, move |db| {
        db.list_jobs(query.client_id.as_deref()).map_err(map_db_err)
    })
    .await?;
    Ok(Json(paginate_vec(res, offset, limit)))
}

pub(crate) async fn list_archived_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let (limit, offset) = resolve_pagination(
        query.limit,
        query.offset,
        DEFAULT_LIST_LIMIT,
        MAX_LIST_LIMIT,
    );
    let res = run_blocking(&state.db, move |db| {
        db.list_archived_jobs(query.client_id.as_deref())
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(paginate_vec(res, offset, limit)))
}

pub(crate) async fn create_job(
    State(state): State<ServerState>,
    Json(job): Json<NewJob>,
) -> Result<Json<Job>, ApiError> {
    let res = run_blocking(&state.db, move |db| db.create_job(&job).map_err(map_db_err)).await?;
    Ok(Json(res))
}

pub(crate) async fn update_job(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
    Json(job): Json<UpdateJob>,
) -> Result<Json<Job>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::update_job(&db, &job_id, job).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_job(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_job(&db, &job_id).map_err(ApiError::from)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn get_job_board(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
) -> Result<Json<JobBoardData>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::get_job_board(&db, &job_id).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_job_pipeline(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
    Json(req): Json<UpdateJobPipeline>,
) -> Result<Json<Vec<PipelineStage>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.update_job_pipeline(&job_id, &req).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn list_job_notes(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
) -> Result<Json<Vec<JobNote>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_job_notes(&job_id).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn add_job_note(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
    Json(body): Json<ClientJobNoteBody>,
) -> Result<Json<JobNote>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::add_job_note(&db, &job_id, &body.content, body.pinned.unwrap_or(false))
            .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_job_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<String>,
    Json(body): Json<ClientJobNoteBody>,
) -> Result<Json<JobNote>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::patch_job_note(&db, &note_id, Some(&body.content), body.pinned).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_job_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_job_note(&note_id).map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_job_attachments(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
) -> Result<Json<Vec<JobAttachment>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_job_attachments(&job_id).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

fn mark_job_attachments_server_stored_or_rollback(
    db: &localats_core::db::Database,
    attachments: &[JobAttachment],
    hashes: &[String],
    storage_dir: &Path,
) -> Result<(), ApiError> {
    if attachments.len() != hashes.len() {
        return Err(ApiError::internal(format!(
            "Job attachment hash count mismatch: {} attachments vs {} hashes",
            attachments.len(),
            hashes.len()
        )));
    }
    let verified_at = now_sync_timestamp();
    let mut failed = Vec::new();
    for (att, sha) in attachments.iter().zip(hashes.iter()) {
        if let Err(e) = mark_file_server_stored_with_retry(
            db,
            FileKind::JobAttachment,
            &att.id,
            sha,
            &verified_at,
        ) {
            let msg = format!(
                "Failed to mark job attachment {} as server-stored: {e}",
                att.id
            );
            tracing::error!(
                attachment_id = %att.id,
                error = %e,
                "Failed to mark job attachment as server-stored"
            );
            failed.push(msg);
        }
    }
    if failed.is_empty() {
        return Ok(());
    }

    let mut rollback_paths = Vec::with_capacity(attachments.len());
    let mut rollback_errors = Vec::new();
    for att in attachments {
        match db.delete_job_attachment(&att.id) {
            Ok(path) => rollback_paths.push(path),
            Err(e) => rollback_errors.push(format!("{}: {e}", att.id)),
        }
    }
    if !rollback_paths.is_empty() {
        localats_core::services::files::delete_stored_files_in_dir(storage_dir, &rollback_paths);
    }
    if !rollback_errors.is_empty() {
        tracing::error!(
            errors = %rollback_errors.join("; "),
            "Failed to roll back job attachments after mark_file_server_stored failure"
        );
    }

    Err(ApiError::internal(failed.join("; ")))
}

pub(crate) async fn upload_job_attachments(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
    mut multipart: Multipart,
) -> Result<Json<Vec<JobAttachment>>, ApiError> {
    let permit = acquire_heavy_work_permit().await?;
    let (initial_staging_bytes, initial_staging_files) =
        ensure_dir_staging_quota(|| Ok(localats_core::get_app_data_dir().join("tmp")), true)
            .await?;

    let batch_dir = tokio::task::spawn_blocking(|| {
        let dir = localats_core::get_app_data_dir()
            .join("tmp")
            .join(format!("localats-jd-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| ApiError::internal(format!("Failed to create temp dir: {e}")))?;
        Ok::<PathBuf, ApiError>(dir)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;
    let mut guard = TempDirGuard::new(batch_dir.clone());

    let mut staged: Vec<(PathBuf, String)> = Vec::new();
    let mut index = 0usize;
    let mut field_count = 0usize;
    let mut batch_bytes: u64 = 0;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("Invalid multipart payload: {e}")))?
    {
        field_count += 1;
        if field_count > MAX_JOB_MULTIPART_FIELDS {
            return Err(ApiError::bad_request(format!(
                "Too many multipart fields (maximum {MAX_JOB_MULTIPART_FIELDS})"
            )));
        }
        let Some(raw_name) = field.file_name().map(str::to_string) else {
            continue;
        };
        if index >= MAX_JOB_UPLOAD_FILES {
            return Err(ApiError::bad_request(format!(
                "Too many files uploaded (maximum {MAX_JOB_UPLOAD_FILES} per request)"
            )));
        }
        if initial_staging_files.saturating_add(index.saturating_add(1)) > MAX_STAGING_TOTAL_FILES {
            return Err(ApiError::insufficient_storage(
                "Staging storage quota exceeded. Please commit or wait for pending uploads to expire and retry.",
            ));
        }
        let safe_name = job_attachments::sanitize_job_filename(&raw_name);
        job_attachments::validate_job_attachment_extension(&safe_name)
            .map_err(|e| ApiError::bad_request(e.to_string()))?;

        let item_dir = batch_dir.join(index.to_string());
        tokio::fs::create_dir_all(&item_dir)
            .await
            .map_err(|e| ApiError::internal(format!("Failed to create temp item dir: {e}")))?;
        let dest = item_dir.join(&safe_name);
        index += 1;

        let mut file = tokio::fs::File::create(&dest)
            .await
            .map_err(|e| ApiError::internal(format!("Failed to create temp file: {e}")))?;
        let mut written: usize = 0;

        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| ApiError::bad_request(format!("Upload stream error: {e}")))?
        {
            written = written.saturating_add(chunk.len());
            if written > job_attachments::MAX_JOB_ATTACHMENT_BYTES {
                return Err(ApiError::bad_request(format!(
                    "{safe_name} exceeds the 25 MB per-file limit"
                )));
            }
            batch_bytes = batch_bytes.saturating_add(chunk.len() as u64);
            if initial_staging_bytes.saturating_add(batch_bytes) > MAX_STAGING_TOTAL_BYTES {
                return Err(ApiError::insufficient_storage(
                    "Staging storage quota exceeded. Please commit or wait for pending uploads to expire and retry.",
                ));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| ApiError::internal(format!("Failed to write temp file: {e}")))?;
        }
        file.flush()
            .await
            .map_err(|e| ApiError::internal(format!("Failed to flush temp file: {e}")))?;

        staged.push((dest, safe_name));
    }

    if staged.is_empty() {
        return Err(ApiError::bad_request("No files uploaded."));
    }

    ensure_dir_staging_quota(|| Ok(localats_core::get_app_data_dir().join("tmp")), false).await?;

    let batch_dir = guard.disarm();
    let db = state.db.clone();
    let attachments = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut inner_guard = TempDirGuard::new(batch_dir);

        // Pre-compute SHA-256 on the staged temp files before committing any DB rows or blobs.
        let mut staged_hashes = Vec::with_capacity(staged.len());
        for (path, name) in &staged {
            let sha = compute_file_sha256(path).map_err(|e| {
                let msg = format!("Failed to hash staged job attachment {name}: {e}");
                tracing::error!(file = %name, error = %e, "Failed to hash staged job attachment");
                ApiError::internal(msg)
            })?;
            staged_hashes.push(sha);
        }

        let out_res =
            job_attachments::attach_job_files_from_paths(&db, &job_id, &staged).map_err(map_db_err);
        let batch_dir = inner_guard.disarm();
        let _ = std::fs::remove_dir_all(&batch_dir);
        let out = out_res?;
        let storage_dir = job_attachments::get_job_description_storage_dir().map_err(|e| {
            let msg = format!("Failed to resolve job description storage dir: {e}");
            tracing::error!(error = %e, "Failed to resolve job description storage dir");
            ApiError::internal(msg)
        })?;
        mark_job_attachments_server_stored_or_rollback(&db, &out, &staged_hashes, &storage_dir)?;
        Ok::<_, ApiError>(out)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;

    Ok(Json(attachments))
}

pub(crate) async fn serve_job_attachment_file(
    State(state): State<ServerState>,
    AxumPath(attachment_id): AxumPath<String>,
) -> Result<Response, ApiError> {
    let attachment_id_for_db = attachment_id.clone();
    let record = run_blocking(&state.db, move |db| {
        db.get_job_attachment(&attachment_id_for_db)
            .map_err(map_db_err)
    })
    .await?
    .ok_or_else(|| ApiError::not_found(format!("Job attachment #{attachment_id} not found")))?;

    let record_id = record.id;
    let record_file_name = record.file_name;
    let record_file_name_for_task = record_file_name.clone();
    let record_file_path = record.file_path;
    let (resolved_path, storage_dir) = tokio::task::spawn_blocking(move || {
        let storage_dir = job_attachments::get_job_description_storage_dir()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let resolved_path = resolve_stored_blob_path(
            &storage_dir,
            FileKind::JobAttachment,
            &record_id,
            &record_file_name_for_task,
            Path::new(&record_file_path),
        );
        Ok::<_, ApiError>((resolved_path, storage_dir))
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;
    let (content_type, disposition_type) =
        job_attachments::content_disposition_for_job_attachment(&record_file_name);
    let safe_name = job_attachments::sanitize_job_filename(&record_file_name);

    serve_managed_file(
        resolved_path,
        move || Ok(storage_dir),
        "Job attachment file is missing from disk",
        "Job attachment file is outside managed storage",
        content_type,
        disposition_type,
        &safe_name,
    )
    .await
}

pub(crate) async fn delete_job_attachment(
    State(state): State<ServerState>,
    AxumPath(attachment_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_job_attachment(&db, &attachment_id).map_err(ApiError::from)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;
    use localats_core::models::NewClient;

    #[tokio::test]
    async fn test_list_jobs_pagination_and_clamping() {
        let db = Database::open_in_memory().expect("in-memory db");
        let client = db
            .create_client(&NewClient {
                name: "Acme".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                fee_percentage: None,
                notes: None,
            })
            .expect("create client");
        for i in 0..5 {
            db.create_job(&NewJob {
                client_id: client.id.clone(),
                title: format!("Role {i:02}"),
                department: None,
                location: None,
                employment_type: None,
                salary_min: None,
                salary_max: None,
                currency: None,
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: None,
                description: None,
                pipeline_stages: None,
                save_as_client_default: None,
            })
            .expect("create job");
        }
        let state = ServerState {
            db,
            auth_token: None,
            loopback_only: true,
        };

        let Json(all) = list_jobs(
            State(state.clone()),
            Query(ListJobsQuery {
                client_id: None,
                limit: None,
                offset: None,
            }),
        )
        .await
        .expect("default list");
        assert_eq!(all.len(), 5);

        let Json(page) = list_jobs(
            State(state.clone()),
            Query(ListJobsQuery {
                client_id: Some(client.id.clone()),
                limit: Some(2),
                offset: Some(1),
            }),
        )
        .await
        .expect("paged list");
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].id, all[1].id);
        assert_eq!(page[1].id, all[2].id);

        let Json(clamped_zero) = list_jobs(
            State(state.clone()),
            Query(ListJobsQuery {
                client_id: None,
                limit: Some(0),
                offset: None,
            }),
        )
        .await
        .expect("zero limit clamped to 1");
        assert_eq!(clamped_zero.len(), 1);

        let Json(past_end) = list_jobs(
            State(state),
            Query(ListJobsQuery {
                client_id: None,
                limit: Some(10),
                offset: Some(50),
            }),
        )
        .await
        .expect("offset past end");
        assert!(past_end.is_empty());
    }

    #[test]
    fn test_mark_job_attachments_server_stored_or_rollback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in_memory().expect("in-memory db");
        let client = db
            .create_client(&NewClient {
                name: "Acme".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                fee_percentage: None,
                notes: None,
            })
            .expect("create client");
        let job = db
            .create_job(&NewJob {
                client_id: client.id.clone(),
                title: "Engineer".to_string(),
                department: None,
                location: None,
                employment_type: None,
                salary_min: None,
                salary_max: None,
                currency: None,
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: None,
                description: None,
                pipeline_stages: None,
                save_as_client_default: None,
            })
            .expect("create job");

        let file_a = dir.path().join("a.pdf");
        std::fs::write(&file_a, b"%PDF-1.4\na").expect("write a");
        let sha_a = compute_file_sha256(&file_a).expect("hash a");
        let att_a = db
            .add_job_attachment(
                &job.id,
                "a.pdf",
                &file_a.to_string_lossy(),
                Some(10),
                Some("application/pdf"),
            )
            .expect("add att_a");

        // Happy path marks attachment as server-stored.
        mark_job_attachments_server_stored_or_rollback(
            &db,
            std::slice::from_ref(&att_a),
            std::slice::from_ref(&sha_a),
            dir.path(),
        )
        .expect("mark ok");
        let item = db
            .get_storage_item(FileKind::JobAttachment, &att_a.id)
            .expect("get storage item")
            .expect("item exists");
        assert!(item.has_remote);
        assert!(!item.has_local);
        assert_eq!(item.sha256.as_deref(), Some(sha_a.as_str()));

        // Partial failure rolls back the committed attachment and removes its file.
        let file_b = dir.path().join("b.pdf");
        std::fs::write(&file_b, b"%PDF-1.4\nb").expect("write b");
        let sha_b = compute_file_sha256(&file_b).expect("hash b");
        let att_b = db
            .add_job_attachment(
                &job.id,
                "b.pdf",
                &file_b.to_string_lossy(),
                Some(10),
                Some("application/pdf"),
            )
            .expect("add att_b");
        let mut missing_att = att_b.clone();
        missing_att.id = "nonexistent-attachment-id".to_string();

        let err = mark_job_attachments_server_stored_or_rollback(
            &db,
            &[att_b.clone(), missing_att],
            &[sha_b.clone(), sha_b],
            dir.path(),
        )
        .unwrap_err();
        assert_eq!(err.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(
            db.get_job_attachment(&att_b.id)
                .expect("query att_b")
                .is_none(),
            "committed attachment should be rolled back on partial failure"
        );
        assert!(
            !file_b.exists(),
            "rolled back attachment blob should be removed from storage dir"
        );
    }
}
