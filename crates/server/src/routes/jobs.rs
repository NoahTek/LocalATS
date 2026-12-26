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
use localats_core::services::storage::{
    compute_file_sha256, resolve_stored_blob_path, FileKind,
};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::common::{
    acquire_heavy_work_permit, map_db_err, run_blocking, serve_managed_file, ApiError,
    ClientJobNoteBody, ServerState, TempDirGuard,
};

#[derive(Deserialize)]
pub(crate) struct ListJobsQuery {
    client_id: Option<String>,
}

pub(crate) async fn list_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_jobs(query.client_id.as_deref()).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn list_archived_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_archived_jobs(query.client_id.as_deref())
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn create_job(
    State(state): State<ServerState>,
    Json(job): Json<NewJob>,
) -> Result<Json<Job>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.create_job(&job).map_err(map_db_err)
    })
    .await?;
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

pub(crate) async fn upload_job_attachments(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<String>,
    mut multipart: Multipart,
) -> Result<Json<Vec<JobAttachment>>, ApiError> {
    let _permit = acquire_heavy_work_permit().await?;
    let batch_dir = localats_core::get_app_data_dir()
        .join("tmp")
        .join(format!("localats-jd-{}", Uuid::new_v4()));
    tokio::fs::create_dir_all(&batch_dir)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to create temp dir: {e}")))?;
    let _guard = TempDirGuard::new(batch_dir.clone());

    let mut staged: Vec<(PathBuf, String)> = Vec::new();
    let mut index = 0usize;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("Invalid multipart payload: {e}")))?
    {
        let Some(raw_name) = field.file_name().map(str::to_string) else {
            continue;
        };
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

    let attachments = run_blocking(&state.db, move |db| {
        let out = job_attachments::attach_job_files_from_paths(&db, &job_id, &staged)
            .map_err(map_db_err)?;
        let verified_at = now_sync_timestamp();
        for att in &out {
            match compute_file_sha256(Path::new(&att.file_path)) {
                Ok(sha) => {
                    if let Err(e) = db.mark_file_server_stored(
                        FileKind::JobAttachment,
                        &att.id,
                        &sha,
                        &verified_at,
                    ) {
                        eprintln!(
                            "[localats-server] Failed to mark job attachment {} as server-stored: {e}",
                            att.id
                        );
                    }
                }
                Err(e) => {
                    eprintln!(
                        "[localats-server] Failed to hash job attachment {} at {}: {e}",
                        att.id, att.file_path
                    );
                }
            }
        }
        Ok(out)
    })
    .await?;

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

    let storage_dir = job_attachments::get_job_description_storage_dir()
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let resolved_path = resolve_stored_blob_path(
        &storage_dir,
        FileKind::JobAttachment,
        &record.id,
        &record.file_name,
        Path::new(&record.file_path),
    );
    let (content_type, disposition_type) =
        job_attachments::content_disposition_for_job_attachment(&record.file_name);
    let safe_name = job_attachments::sanitize_job_filename(&record.file_name);

    serve_managed_file(
        resolved_path,
        job_attachments::get_job_description_storage_dir,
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
