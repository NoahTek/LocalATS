use localats_core::db::Database;
use localats_core::models::{Client, ClientNote, NewClient, UpdateClient};
use localats_core::services::ats;
use tauri::State;

use super::{err_str, run_db};

#[tauri::command]
pub async fn list_clients(db: State<'_, Database>) -> Result<Vec<Client>, String> {
    run_db(db, |db| db.list_clients().map_err(err_str)).await
}

#[tauri::command]
pub async fn list_archived_clients(db: State<'_, Database>) -> Result<Vec<Client>, String> {
    run_db(db, |db| db.list_archived_clients().map_err(err_str)).await
}

#[tauri::command]
pub async fn create_client(db: State<'_, Database>, client: NewClient) -> Result<Client, String> {
    run_db(db, move |db| db.create_client(&client).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_client(
    db: State<'_, Database>,
    client_id: String,
    client: UpdateClient,
) -> Result<Client, String> {
    run_db(db, move |db| {
        ats::update_client(db, &client_id, client).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn delete_client(db: State<'_, Database>, client_id: String) -> Result<(), String> {
    run_db(db, move |db| {
        ats::delete_client(db, &client_id).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn list_client_notes(
    db: State<'_, Database>,
    client_id: String,
) -> Result<Vec<ClientNote>, String> {
    run_db(db, move |db| {
        db.list_client_notes(&client_id).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn add_client_note(
    db: State<'_, Database>,
    client_id: String,
    content: String,
    pinned: Option<bool>,
) -> Result<ClientNote, String> {
    run_db(db, move |db| {
        ats::add_client_note(db, &client_id, &content, pinned.unwrap_or(false))
            .map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn update_client_note(
    db: State<'_, Database>,
    note_id: String,
    content: String,
    pinned: Option<bool>,
) -> Result<ClientNote, String> {
    run_db(db, move |db| {
        ats::patch_client_note(db, &note_id, Some(&content), pinned).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn delete_client_note(db: State<'_, Database>, note_id: String) -> Result<(), String> {
    run_db(db, move |db| {
        db.delete_client_note(&note_id).map_err(err_str)
    })
    .await
}
