mod commands;
mod seed;

use localats_core::db::Database;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let db = Database::open_default()?;
            seed::seed_sample_data_if_empty(&db)?;
            app.manage(db);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_clients,
            commands::create_client,
            commands::list_jobs,
            commands::create_job,
            commands::get_job_board,
            commands::move_candidate_stage,
            commands::submit_candidate_to_job,
            commands::list_candidates,
            commands::search_candidates,
            commands::query_talent_pool,
            commands::create_candidate,
            commands::update_candidate,
            commands::delete_candidate,
            commands::update_application_rating,
            commands::update_application_status,
            commands::get_candidate_details,
            commands::add_note,
            commands::update_note,
            commands::delete_note,
            commands::ingest_resumes,
            commands::preview_ingest_resumes,
            commands::commit_ingest_resumes,
            commands::open_resume_external,
        ])
        .run(tauri::generate_context!())
        .expect("error while running LocalATS Tauri application");
}
