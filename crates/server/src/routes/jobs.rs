use std::path::PathBuf;

use axum::body::Body;
use axum::extract::{Multipart, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use localats_core::models::{
    Job, JobAttachment, JobNote, NewJob, PipelineStage, UpdateJob, UpdateJobPipeline,
};
use localats_core::services::ats::{self, JobBoardData};
use localats_core::services::job_attachments;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::common::{map_ats_err, run_blocking, ApiError, ClientJobNoteBody, ServerState};

#[derive(Deserialize)]
pub(crate) struct ListJobsQuery {
    client_id: Option<i64>,
}

pub(crate) async fn list_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_jobs(query.client_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn list_archived_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_archived_jobs(query.client_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn create_job(
    State(state): State<ServerState>,
    Json(job): Json<NewJob>,
) -> Result<Json<Job>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.create_job(&job)
            .map_err(|e| ApiError::bad_request(e.to_string()))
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
        let job = db
            .get_job(job_id)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        if job.is_none() {
            return Err(ApiError::not_found(format!("Job #{job_id} not found")));
        }
        ats::get_job_board(&db, job_id).map_err(ApiError::internal)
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
        db.update_job_pipeline(job_id, &req)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn list_job_notes(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<Json<Vec<JobNote>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_job_notes(job_id)
            .map_err(|e| ApiError::internal(e.to_string()))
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
            .map_err(ApiError::bad_request)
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
        ats::update_job_note(&db, note_id, &body.content, body.pinned.unwrap_or(false))
            .map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_job_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_job_note(note_id)
            .map_err(|e| map_ats_err(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub(crate) async fn list_job_attachments(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<Json<Vec<JobAttachment>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_job_attachments(job_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn upload_job_attachments(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    mut multipart: Multipart,
) -> Result<Json<Vec<JobAttachment>>, ApiError> {
    let batch_dir = std::env::temp_dir().join(format!("localats-jd-{}", Uuid::new_v4()));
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
        let mut out = Vec::with_capacity(staged.len());
        for (temp_path, original_name) in staged {
            let record = job_attachments::attach_job_file_from_path(
                &db,
                job_id,
                &temp_path,
                Some(&original_name),
            )
            .map_err(|e| map_ats_err(e.to_string()))?;
            out.push(record);
        }
        Ok(out)
    })
    .await?;

    Ok(Json(attachments))
}

pub(crate) async fn serve_job_attachment_file(
    State(state): State<ServerState>,
    AxumPath(attachment_id): AxumPath<i64>,
) -> Result<Response, ApiError> {
    let record = run_blocking(&state.db, move |db| {
        db.get_job_attachment(attachment_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?
    .ok_or_else(|| ApiError::not_found(format!("Job attachment #{attachment_id} not found")))?;

    let path = PathBuf::from(&record.file_path);
    if !job_attachments::is_in_job_description_storage_dir(&path) {
        return Err(ApiError::not_found(
            "Job attachment file is outside managed storage",
        ));
    }

    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| ApiError::not_found("Job attachment file is missing from disk"))?;

    let (content_type, disposition_type) =
        job_attachments::content_disposition_for_job_attachment(&record.file_name);
    let safe_name = job_attachments::sanitize_job_filename(&record.file_name).replace('"', "");
    let disposition = format!("{disposition_type}; filename=\"{safe_name}\"");

    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );

    Ok((headers, body).into_response())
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
