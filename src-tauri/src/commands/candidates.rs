use localats_core::db::Database;
use localats_core::models::{
    CandidateNote, CandidatePoolEntry, CandidateProfile, CandidateSource, NewCandidateProfile,
    TagRecord, UpdateCandidateProfile,
};
use localats_core::services::ats::{self, CandidateDetails};
use localats_core::services::storage::FileKind;
use tauri::State;

use super::{delete_managed_file_and_cancel_upload, err_str, run_db};

#[tauri::command]
pub async fn list_candidates(
    db: State<'_, Database>,
    source_filter: Option<String>,
) -> Result<Vec<CandidateProfile>, String> {
    run_db(db, move |db| {
        db.list_candidate_profiles(source_filter.as_deref())
            .map_err(err_str)
    })
    .await
}

pub(crate) fn clamp_candidate_limit(limit: Option<usize>) -> Option<usize> {
    limit.map(|l| l.clamp(1, 500))
}

pub(crate) fn clamp_talent_pool_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(200).clamp(1, 500)
}

#[tauri::command]
pub async fn search_candidates(
    db: State<'_, Database>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<CandidateProfile>, String> {
    let limit = clamp_candidate_limit(limit);
    run_db(db, move |db| {
        ats::search_candidates(db, &query, limit).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn query_talent_pool(
    db: State<'_, Database>,
    query: String,
    source_filter: Option<String>,
    limit: Option<usize>,
    status_filter: Option<String>,
    tag_filter: Option<String>,
) -> Result<Vec<CandidatePoolEntry>, String> {
    let limit = clamp_talent_pool_limit(limit);
    run_db(db, move |db| {
        db.query_talent_pool(
            &query,
            source_filter.as_deref(),
            limit,
            status_filter.as_deref(),
            tag_filter.as_deref(),
        )
        .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn create_candidate(
    db: State<'_, Database>,
    profile: NewCandidateProfile,
) -> Result<CandidateProfile, String> {
    run_db(db, move |db| {
        db.create_candidate_profile(&profile).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn update_candidate(
    db: State<'_, Database>,
    candidate_id: String,
    profile: UpdateCandidateProfile,
) -> Result<CandidateProfile, String> {
    run_db(db, move |db| {
        ats::update_candidate(db, &candidate_id, profile).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn delete_candidate(db: State<'_, Database>, candidate_id: String) -> Result<(), String> {
    run_db(db, move |db| {
        ats::delete_candidate(db, &candidate_id).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn retag_all_candidates(db: State<'_, Database>) -> Result<usize, String> {
    run_db(db, |db| db.retag_all_candidates().map_err(err_str)).await
}

#[tauri::command]
pub async fn update_application_rating(
    db: State<'_, Database>,
    application_id: String,
    rating: Option<i32>,
) -> Result<(), String> {
    run_db(db, move |db| {
        db.update_application_rating(&application_id, rating)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn update_application_status(
    db: State<'_, Database>,
    application_id: String,
    status: String,
) -> Result<(), String> {
    run_db(db, move |db| {
        db.update_application_status(&application_id, &status)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn delete_job_application(
    db: State<'_, Database>,
    application_id: String,
) -> Result<(), String> {
    run_db(db, move |db| {
        ats::delete_job_application(db, &application_id).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn delete_candidate_resume(
    db: State<'_, Database>,
    resume_id: String,
) -> Result<(), String> {
    run_db(db, move |db| {
        delete_managed_file_and_cancel_upload(db, FileKind::Resume, &resume_id)
    })
    .await
}

pub(crate) fn sanitize_save_filename(filename: &str) -> String {
    std::path::Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("export.txt")
        .to_string()
}

#[tauri::command]
pub async fn save_text_file(
    app: tauri::AppHandle,
    contents: String,
    filename: String,
    filter_name: Option<String>,
    filter_extensions: Option<Vec<String>>,
) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;

    let safe_filename = sanitize_save_filename(&filename);

    tauri::async_runtime::spawn_blocking(move || {
        let mut builder = app.dialog().file().set_file_name(&safe_filename);
        if let (Some(name), Some(exts)) = (filter_name.as_deref(), filter_extensions.as_deref()) {
            let ext_refs: Vec<&str> = exts.iter().map(String::as_str).collect();
            if !ext_refs.is_empty() {
                builder = builder.add_filter(name, &ext_refs);
            }
        }
        let Some(file_path) = builder.blocking_save_file() else {
            return Ok(false);
        };
        let path = file_path.into_path().map_err(|e| e.to_string())?;
        std::fs::write(&path, contents).map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn list_sources(db: State<'_, Database>) -> Result<Vec<CandidateSource>, String> {
    run_db(db, |db| db.list_candidate_sources().map_err(err_str)).await
}

#[tauri::command]
pub async fn create_source(
    db: State<'_, Database>,
    label: String,
) -> Result<CandidateSource, String> {
    run_db(db, move |db| {
        db.create_candidate_source(&label).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn update_source(
    db: State<'_, Database>,
    source_id: String,
    label: String,
) -> Result<CandidateSource, String> {
    run_db(db, move |db| {
        db.update_candidate_source(&source_id, &label)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn delete_source(db: State<'_, Database>, source_id: String) -> Result<(), String> {
    run_db(db, move |db| {
        db.delete_candidate_source(&source_id).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn list_tags(db: State<'_, Database>) -> Result<Vec<TagRecord>, String> {
    run_db(db, |db| db.list_tags().map_err(err_str)).await
}

#[tauri::command]
pub async fn create_tag(db: State<'_, Database>, name: String) -> Result<TagRecord, String> {
    run_db(db, move |db| db.create_tag(&name).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_tag(
    db: State<'_, Database>,
    tag_id: String,
    name: String,
) -> Result<TagRecord, String> {
    run_db(db, move |db| db.update_tag(&tag_id, &name).map_err(err_str)).await
}

#[tauri::command]
pub async fn delete_tag(db: State<'_, Database>, tag_id: String) -> Result<(), String> {
    run_db(db, move |db| db.delete_tag(&tag_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn get_candidate_details(
    db: State<'_, Database>,
    candidate_id: String,
) -> Result<Option<CandidateDetails>, String> {
    run_db(db, move |db| {
        ats::get_candidate_details(db, &candidate_id).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn add_note(
    db: State<'_, Database>,
    candidate_id: String,
    job_application_id: Option<String>,
    content: String,
    pinned: Option<bool>,
) -> Result<CandidateNote, String> {
    run_db(db, move |db| {
        ats::add_note(
            db,
            &candidate_id,
            job_application_id.as_deref(),
            &content,
            pinned.unwrap_or(false),
        )
        .map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn update_note(
    db: State<'_, Database>,
    note_id: String,
    content: String,
    job_application_id: Option<String>,
    pinned: Option<bool>,
) -> Result<CandidateNote, String> {
    run_db(db, move |db| {
        ats::patch_note(
            db,
            &note_id,
            Some(&content),
            Some(job_application_id.as_deref()),
            pinned,
        )
        .map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn delete_note(db: State<'_, Database>, note_id: String) -> Result<(), String> {
    run_db(db, move |db| db.delete_note(&note_id).map_err(err_str)).await
}
