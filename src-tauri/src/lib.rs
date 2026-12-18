mod commands;

use std::time::Duration;
use localats_core::db::Database;
use localats_core::services::resume::cleanup_stale_staging_dirs;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            cleanup_stale_staging_dirs(Duration::ZERO);
            let db = Database::open_default()?;
            let should_seed = std::env::var("LOCALATS_SEED")
                .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "no"))
                .unwrap_or(true);
            if should_seed {
                localats_core::seed::seed_sample_data_if_empty(&db)?;
            }
            app.manage(db);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_clients,
            commands::list_archived_clients,
            commands::create_client,
            commands::update_client,
            commands::delete_client,
            commands::list_jobs,
            commands::list_archived_jobs,
            commands::create_job,
            commands::update_job,
            commands::delete_job,
            commands::get_job_board,
            commands::get_overview_data,
            commands::update_job_pipeline,
            commands::move_candidate_stage,
            commands::submit_candidate_to_job,
            commands::list_candidates,
            commands::search_candidates,
            commands::query_talent_pool,
            commands::create_candidate,
            commands::update_candidate,
            commands::delete_candidate,
            commands::retag_all_candidates,
            commands::update_application_rating,
            commands::update_application_status,
            commands::delete_job_application,
            commands::delete_candidate_resume,
            commands::save_text_file,
            commands::list_sources,
            commands::create_source,
            commands::update_source,
            commands::delete_source,
            commands::list_tags,
            commands::create_tag,
            commands::update_tag,
            commands::delete_tag,
            commands::get_candidate_details,
            commands::add_note,
            commands::update_note,
            commands::delete_note,
            commands::list_client_notes,
            commands::add_client_note,
            commands::update_client_note,
            commands::delete_client_note,
            commands::list_job_notes,
            commands::add_job_note,
            commands::update_job_note,
            commands::delete_job_note,
            commands::ingest_resumes,
            commands::preview_ingest_resumes,
            commands::reparse_staged_resume,
            commands::reparse_candidate_resume,
            commands::update_candidate_resume_text,
            commands::commit_ingest_resumes,
            commands::open_resume_external,
            commands::get_ocr_engine,
            commands::set_ocr_engine,
            commands::list_calendar_events,
            commands::create_calendar_event,
            commands::update_calendar_event,
            commands::delete_calendar_event,
            commands::list_event_notes,
            commands::add_event_note,
            commands::update_event_note,
            commands::delete_event_note,
            commands::get_updater_target,
        ])
        .run(tauri::generate_context!())
        .expect("error while running LocalATS Tauri application");
}
