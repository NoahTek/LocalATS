use serde::{Deserialize, Serialize};

use super::{map_db_err, merge_opt_copy, merge_opt_text, AtsError};
use crate::db::Database;
use crate::models::calendar::deserialize_double_option;
use crate::models::{Client, NewClient, UpdateClient};
use crate::services::job_attachments;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchClient {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub website: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_email: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub fee_percentage: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub notes: Option<Option<String>>,
    pub status: Option<String>,
}

/// Normalize and update a client account.
pub fn update_client(
    db: &Database,
    client_id: &str,
    mut client: UpdateClient,
) -> Result<Client, AtsError> {
    client.name = client.name.trim().to_string();
    if client.name.is_empty() {
        return Err(AtsError::Validation(
            "Client name cannot be empty.".to_string(),
        ));
    }
    if let Some(status) = client.status.take() {
        let trimmed = status.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            if !matches!(trimmed.as_str(), "active" | "archived") {
                return Err(AtsError::Validation(format!(
                    "Invalid client status: {status}"
                )));
            }
            client.status = Some(trimmed);
        }
    }
    db.update_client(client_id, &client).map_err(map_db_err)
}

/// Delete a client account, cascade-delete its jobs and applications, and clean up managed job description files.
pub fn delete_client(db: &Database, client_id: &str) -> Result<(), AtsError> {
    let paths = db.delete_client(client_id).map_err(map_db_err)?;
    job_attachments::delete_stored_job_files(&paths);
    Ok(())
}

/// Partially update a client account, preserving omitted fields and clearing `Some(None)` nullable fields.
pub fn patch_client(
    db: &Database,
    client_id: &str,
    patch: PatchClient,
) -> Result<Client, AtsError> {
    db.patch_client_tx(
        client_id,
        |existing| {
            let existing = existing
                .ok_or_else(|| AtsError::NotFound(format!("Client {client_id} not found")))?;

            let name = match patch.name {
                Some(n) => {
                    let trimmed = n.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation(
                            "Client name cannot be empty.".to_string(),
                        ));
                    }
                    trimmed.to_string()
                }
                None => existing.name,
            };

            let status = match patch.status {
                Some(s) => {
                    let trimmed = s.trim().to_ascii_lowercase();
                    if !matches!(trimmed.as_str(), "active" | "archived") {
                        return Err(AtsError::Validation(format!("Invalid client status: {s}")));
                    }
                    Some(trimmed)
                }
                None => Some(existing.status),
            };

            Ok(UpdateClient {
                name,
                website: merge_opt_text(existing.website, patch.website),
                contact_name: merge_opt_text(existing.contact_name, patch.contact_name),
                contact_email: merge_opt_text(existing.contact_email, patch.contact_email),
                contact_phone: merge_opt_text(existing.contact_phone, patch.contact_phone),
                fee_percentage: merge_opt_copy(existing.fee_percentage, patch.fee_percentage),
                notes: merge_opt_text(existing.notes, patch.notes),
                status,
            })
        },
        map_db_err,
    )
}

pub fn list_clients(
    db: &Database,
    status_filter: Option<&str>,
) -> Result<Vec<Client>, AtsError> {
    match status_filter
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        None | Some("active") => db.list_clients().map_err(map_db_err),
        Some("archived") => db.list_archived_clients().map_err(map_db_err),
        Some("all") => {
            let mut clients = db.list_clients().map_err(map_db_err)?;
            clients.extend(db.list_archived_clients().map_err(map_db_err)?);
            Ok(clients)
        }
        Some(other) => Err(AtsError::Validation(format!(
            "Invalid client status filter: {other}"
        ))),
    }
}

pub fn get_client(db: &Database, client_id: &str) -> Result<Client, AtsError> {
    db.get_client(client_id)
        .map_err(map_db_err)?
        .ok_or_else(|| AtsError::NotFound(format!("Client {client_id} not found")))
}

pub fn create_client(db: &Database, mut client: NewClient) -> Result<Client, AtsError> {
    client.name = client.name.trim().to_string();
    if client.name.is_empty() {
        return Err(AtsError::Validation(
            "Client name cannot be empty.".to_string(),
        ));
    }
    db.create_client(&client).map_err(map_db_err)
}
