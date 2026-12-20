use std::path::PathBuf;

use axum::extract::{Multipart, Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use localats_core::models::{
    Job, JobAttachment, JobNote, NewJob, PipelineStage, UpdateJob, UpdateJobPipeline,
};
use localats_core::services::ats::{self, JobBoardData};
use localats_core::services::job_attachments;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::common::{
    map_ats_err, map_db_err, run_blocking, serve_file_response, ApiError, ClientJobNoteBody,
    ServerState,
};

#[derive(Deserialize)]
pub(crate) struct ListJobsQuery {
    client_id: Option<i64>,
}

pub(crate) async fn list_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_jobs(query.client_id).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn list_archived_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_archived_jobs(query.client_id).map_err(map_db_err)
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
    AxumPath(job_id): AxumPath<i64>,
    Json(job): Json<UpdateJob>,
) -> Result<Json<Job>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::update_job(&db, job_id, job).map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_job(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_job(&db, job_id).map_err(map_ats_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn get_job_board(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<Json<JobBoardData>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        let job = db.get_job(job_id).map_err(map_db_err)?;
        if job.is_none() {
            return Err(ApiError::not_found(format!("Job #{job_id} not found")));
        }
        ats::get_job_board(&db, job_id).map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_job_pipeline(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    Json(req): Json<UpdateJobPipeline>,
) -> Result<Json<Vec<PipelineStage>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.update_job_pipeline(job_id, &req).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn list_job_notes(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<Json<Vec<JobNote>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_job_notes(job_id).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn add_job_note(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    Json(body): Json<ClientJobNoteBody>,
) -> Result<Json<JobNote>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::add_job_note(&db, job_id, &body.content, body.pinned.unwrap_or(false))
            .map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_job_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
    Json(body): Json<ClientJobNoteBody>,
) -> Result<Json<JobNote>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::patch_job_note(&db, note_id, Some(&body.content), body.pinned).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_job_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_job_note(note_id).map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

struct TempDirGuard {
    path: Option<PathBuf>,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn_blocking(move || {
                    let _ = std::fs::remove_dir_all(path);
                });
            } else {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }
}

pub(crate) async fn list_job_attachments(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<Json<Vec<JobAttachment>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_job_attachments(job_id).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn upload_job_attachments(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    mut multipart: Multipart,
) -> Result<Json<Vec<JobAttachment>>, ApiError> {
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
        job_attachments::attach_job_files_from_paths(&db, job_id, &staged).map_err(map_db_err)
    })
    .await?;

    Ok(Json(attachments))
}

pub(crate) async fn serve_job_attachment_file(
    State(state): State<ServerState>,
    AxumPath(attachment_id): AxumPath<i64>,
) -> Result<Response, ApiError> {
    let record = run_blocking(&state.db, move |db| {
        db.get_job_attachment(attachment_id).map_err(map_db_err)
    })
    .await?
    .ok_or_else(|| ApiError::not_found(format!("Job attachment #{attachment_id} not found")))?;

    let raw_path = PathBuf::from(&record.file_path);
    let canonical_path = tokio::task::spawn_blocking(move || {
        let storage_dir = job_attachments::get_job_description_storage_dir()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let canonical_storage = std::fs::canonicalize(&storage_dir)
            .map_err(|_| ApiError::not_found("Job attachment file is missing from disk"))?;
        let canonical_file = std::fs::canonicalize(&raw_path)
            .map_err(|_| ApiError::not_found("Job attachment file is missing from disk"))?;
        if !canonical_file.starts_with(&canonical_storage) {
            return Err(ApiError::forbidden(
                "Job attachment file is outside managed storage",
            ));
        }
        Ok::<PathBuf, ApiError>(canonical_file)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;

    let (content_type, disposition_type) =
        job_attachments::content_disposition_for_job_attachment(&record.file_name);
    let safe_name = job_attachments::sanitize_job_filename(&record.file_name).replace('"', "");

    serve_file_response(&canonical_path, content_type, disposition_type, &safe_name).await
}

pub(crate) async fn delete_job_attachment(
    State(state): State<ServerState>,
    AxumPath(attachment_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_job_attachment(&db, attachment_id).map_err(map_ats_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
