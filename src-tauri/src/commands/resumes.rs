use std::path::Path;

use localats_core::db::Database;
use localats_core::services::ats::{self, CandidateDetails};
use localats_core::services::resume::{
    self, CommitIngestResult, CommitResumeItem, PreviewIngestResult, ResumePreviewItem,
};
use localats_core::services::storage::FileKind;
use tauri::State;

use crate::sync::config::load_sync_config;
use crate::sync::worker::SyncManager;

use super::{ensure_local_file_for_open, err_str, queue_file_upload_if_needed, run_db};

/// Security tradeoff: accepts raw WebView-supplied local paths selected via the native
/// file dialog or drag-and-drop. Enforcing a dialog-issued token allowlist would break
/// drag-and-drop unless drag events also mint tokens; kept as a desktop-only IPC command.
#[tauri::command]
pub async fn preview_ingest_resumes(
    db: State<'_, Database>,
    paths: Vec<String>,
) -> Result<PreviewIngestResult, String> {
    run_db(db, move |db| Ok(resume::preview_resume_files(db, &paths))).await
}

pub(crate) fn ensure_in_staging_dir(staged_path: &str) -> Result<(), String> {
    if !resume::is_in_staging_dir(Path::new(staged_path)) {
        return Err("Invalid or expired staged file reference".to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn reparse_staged_resume(
    db: State<'_, Database>,
    staged_path: String,
    file_name: String,
    ocr_engine: String,
) -> Result<ResumePreviewItem, String> {
    run_db(db, move |db| {
        ensure_in_staging_dir(&staged_path)?;
        Ok(resume::reparse_staged_resume(
            db,
            &staged_path,
            &file_name,
            &ocr_engine,
        ))
    })
    .await
}

#[tauri::command]
pub async fn reparse_candidate_resume(
    db: State<'_, Database>,
    candidate_id: String,
    resume_id: String,
    ocr_engine: String,
) -> Result<CandidateDetails, String> {
    run_db(db, move |db| {
        resume::reparse_candidate_resume(db, &candidate_id, &resume_id, &ocr_engine)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn update_candidate_resume_text(
    db: State<'_, Database>,
    candidate_id: String,
    resume_id: String,
    raw_text: String,
) -> Result<CandidateDetails, String> {
    run_db(db, move |db| {
        ats::update_candidate_resume_text(db, &candidate_id, &resume_id, &raw_text)
            .map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn commit_ingest_resumes(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<CommitResumeItem>,
    source: Option<String>,
    job_id: Option<String>,
) -> Result<CommitIngestResult, String> {
    let (result, queued_any) = run_db(db, move |db| {
        let mut res = resume::commit_reviewed_resumes_checked(
            db,
            &items,
            source.as_deref(),
            job_id.as_deref(),
            true,
        );
        let config = match load_sync_config() {
            Ok(cfg) => Some(cfg),
            Err(err) => {
                res.errors.push(format!(
                    "Failed to load sync configuration; skipping upload queueing: {err}"
                ));
                None
            }
        };
        let mut queued = false;
        if let Some(ref config) = config {
            for entry in &res.ingested {
                match queue_file_upload_if_needed(
                    db,
                    FileKind::Resume,
                    &entry.resume.id,
                    Path::new(&entry.resume.file_path),
                    config,
                ) {
                    Ok(true) => queued = true,
                    Ok(false) => {}
                    Err(err) => {
                        res.errors.push(format!(
                            "Failed to queue sync upload for '{}': {err}",
                            entry.resume.file_name
                        ));
                    }
                }
            }
        }
        Ok((res, queued))
    })
    .await?;

    if queued_any {
        manager.trigger();
    }
    Ok(result)
}

#[tauri::command]
pub async fn open_resume_external(
    db: State<'_, Database>,
    resume_id: String,
) -> Result<(), String> {
    let (storage_dir, config) = tauri::async_runtime::spawn_blocking(|| {
        let storage_dir = resume::get_resume_storage_dir().map_err(err_str)?;
        let config = load_sync_config().map_err(err_str)?;
        Ok::<_, String>((storage_dir, config))
    })
    .await
    .map_err(|e| e.to_string())??;
    let canonical_path = ensure_local_file_for_open(
        db.inner(),
        FileKind::Resume,
        &resume_id,
        storage_dir,
        &config,
        None,
    )
    .await?;
    tauri::async_runtime::spawn_blocking(move || {
        resume::open_resume_in_external_viewer(&canonical_path).map_err(err_str)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_ocr_engine(db: State<'_, Database>) -> Result<String, String> {
    run_db(db, |db| {
        Ok(resume::resolve_ocr_engine(db).as_str().to_string())
    })
    .await
}

#[tauri::command]
pub async fn set_ocr_engine(db: State<'_, Database>, engine: String) -> Result<String, String> {
    run_db(db, move |db| {
        let parsed = resume::OcrEngine::from_str_lossy(&engine);
        db.set_setting("ocr_engine", parsed.as_str())
            .map_err(err_str)?;
        Ok(parsed.as_str().to_string())
    })
    .await
}
