mod commands;
pub mod sync;

use localats_core::db::Database;
use localats_core::run_startup_maintenance;
use tauri::Manager;
use tracing_subscriber::EnvFilter;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .setup(|app| {
            let db = Database::open_default()?;
            run_startup_maintenance(&db)?;
            app.manage(db);
            app.manage(sync::worker::SyncManager::new());
            sync::worker::spawn_sync_worker(app.handle().clone());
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
            commands::list_job_attachments,
            commands::attach_job_file,
            commands::delete_job_attachment,
            commands::open_job_attachment_external,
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
            commands::get_sync_config,
            commands::save_sync_config,
            commands::test_server_connection,
            commands::trigger_sync_now,
            commands::get_sync_status,
            commands::list_sync_conflicts,
            commands::retry_sync_conflict,
            commands::resolve_sync_conflict,
            commands::list_storage_items,
            commands::get_storage_summary,
            commands::audit_local_storage,
            commands::audit_server_storage,
            commands::repair_storage,
            commands::bulk_backup_files,
            commands::bulk_download_files,
            commands::bulk_remove_local_files,
            commands::bulk_remove_remote_files,
        ])
        .build(tauri::generate_context!())
        .expect("error while building LocalATS Tauri application")
        .run(|app_handle, event| {
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                if let Some(manager) = app_handle.try_state::<sync::worker::SyncManager>() {
                    manager.shutdown();
                }
            }
        });
}
