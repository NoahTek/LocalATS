use std::path::Path;

use localats_core::db::Database;
use localats_core::models::{
    Job, JobApplication, JobAttachment, JobNote, NewJob, NewJobApplication, PipelineStage,
    UpdateJob, UpdateJobPipeline,
};
use localats_core::services::ats::{self, JobBoardData, OverviewData};
use localats_core::services::job_attachments;
use localats_core::services::storage::FileKind;
use tauri::State;

use crate::sync::config::load_sync_config;
use crate::sync::worker::SyncManager;

use super::{
    delete_managed_file_and_cancel_upload, ensure_local_file_for_open, err_str,
    queue_file_upload_if_needed, run_db,
};

#[tauri::command]
pub async fn list_jobs(
    db: State<'_, Database>,
    client_id: Option<String>,
) -> Result<Vec<Job>, String> {
    run_db(db, move |db| {
        db.list_jobs(client_id.as_deref()).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn list_archived_jobs(
    db: State<'_, Database>,
    client_id: Option<String>,
) -> Result<Vec<Job>, String> {
    run_db(db, move |db| {
        db.list_archived_jobs(client_id.as_deref()).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn create_job(db: State<'_, Database>, job: NewJob) -> Result<Job, String> {
    run_db(db, move |db| db.create_job(&job).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_job(
    db: State<'_, Database>,
    job_id: String,
    job: UpdateJob,
) -> Result<Job, String> {
    run_db(db, move |db| {
        ats::update_job(db, &job_id, job).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn delete_job(db: State<'_, Database>, job_id: String) -> Result<(), String> {
    run_db(db, move |db| {
        ats::delete_job(db, &job_id).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn get_job_board(
    db: State<'_, Database>,
    job_id: String,
) -> Result<JobBoardData, String> {
    run_db(db, move |db| {
        ats::get_job_board(db, &job_id).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn get_overview_data(db: State<'_, Database>) -> Result<OverviewData, String> {
    run_db(db, |db| ats::get_overview_data(db).map_err(String::from)).await
}

#[tauri::command]
pub async fn update_job_pipeline(
    db: State<'_, Database>,
    job_id: String,
    payload: UpdateJobPipeline,
) -> Result<Vec<PipelineStage>, String> {
    run_db(db, move |db| {
        db.update_job_pipeline(&job_id, &payload).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn move_candidate_stage(
    db: State<'_, Database>,
    application_id: String,
    target_stage_id: String,
    new_position: i32,
) -> Result<(), String> {
    run_db(db, move |db| {
        db.move_candidate_stage(&application_id, &target_stage_id, new_position)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn submit_candidate_to_job(
    db: State<'_, Database>,
    application: NewJobApplication,
) -> Result<JobApplication, String> {
    run_db(db, move |db| {
        db.submit_candidate_to_job(&application).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn list_job_notes(
    db: State<'_, Database>,
    job_id: String,
) -> Result<Vec<JobNote>, String> {
    run_db(db, move |db| db.list_job_notes(&job_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn add_job_note(
    db: State<'_, Database>,
    job_id: String,
    content: String,
    pinned: Option<bool>,
) -> Result<JobNote, String> {
    run_db(db, move |db| {
        ats::add_job_note(db, &job_id, &content, pinned.unwrap_or(false)).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn update_job_note(
    db: State<'_, Database>,
    note_id: String,
    content: String,
    pinned: Option<bool>,
) -> Result<JobNote, String> {
    run_db(db, move |db| {
        ats::patch_job_note(db, &note_id, Some(&content), pinned).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn delete_job_note(db: State<'_, Database>, note_id: String) -> Result<(), String> {
    run_db(db, move |db| db.delete_job_note(&note_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn list_job_attachments(
    db: State<'_, Database>,
    job_id: String,
) -> Result<Vec<JobAttachment>, String> {
    run_db(db, move |db| {
        db.list_job_attachments(&job_id).map_err(err_str)
    })
    .await
}

/// Security tradeoff: accepts a raw WebView-supplied local path selected via the native
/// file dialog or drag-and-drop. Enforcing a dialog-issued token allowlist would break
/// drag-and-drop unless drag events also mint tokens; kept as a desktop-only IPC command.
#[tauri::command]
pub async fn attach_job_file(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    job_id: String,
    file_path: String,
) -> Result<JobAttachment, String> {
    let (attachment, queued) = run_db(db, move |db| {
        let config = load_sync_config().map_err(err_str)?;
        let att =
            job_attachments::attach_job_file_from_path(db, &job_id, Path::new(&file_path), None)
                .map_err(err_str)?;
        let queued = queue_file_upload_if_needed(
            db,
            FileKind::JobAttachment,
            &att.id,
            Path::new(&att.file_path),
            &config,
        )?;
        Ok((att, queued))
    })
    .await?;

    if queued {
        manager.trigger();
    }
    Ok(attachment)
}

#[tauri::command]
pub async fn delete_job_attachment(
    db: State<'_, Database>,
    attachment_id: String,
) -> Result<(), String> {
    run_db(db, move |db| {
        delete_managed_file_and_cancel_upload(db, FileKind::JobAttachment, &attachment_id)
    })
    .await
}

#[tauri::command]
pub async fn open_job_attachment_external(
    db: State<'_, Database>,
    attachment_id: String,
) -> Result<(), String> {
    let (storage_dir, config) = tauri::async_runtime::spawn_blocking(|| {
        let storage_dir = job_attachments::get_job_description_storage_dir().map_err(err_str)?;
        let config = load_sync_config().map_err(err_str)?;
        Ok::<_, String>((storage_dir, config))
    })
    .await
    .map_err(|e| e.to_string())??;
    let canonical_path = ensure_local_file_for_open(
        db.inner(),
        FileKind::JobAttachment,
        &attachment_id,
        storage_dir,
        &config,
        None,
    )
    .await?;
    tauri::async_runtime::spawn_blocking(move || {
        job_attachments::open_job_attachment_in_external_viewer(&canonical_path).map_err(err_str)
    })
    .await
    .map_err(|e| e.to_string())?
}
