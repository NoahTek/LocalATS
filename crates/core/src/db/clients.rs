use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

use crate::models::{Client, NewClient, UpdateClient};

use super::Database;

const CLIENT_COLS: &str = "\
    id, name, website, contact_name, contact_email, contact_phone, \
    fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at";

fn map_client_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Client> {
    let default_stages_json: Option<String> = row.get(8)?;
    let default_pipeline_stages =
        default_stages_json.and_then(|s| serde_json::from_str(&s).ok());
    Ok(Client {
        id: row.get(0)?,
        name: row.get(1)?,
        website: row.get(2)?,
        contact_name: row.get(3)?,
        contact_email: row.get(4)?,
        contact_phone: row.get(5)?,
        fee_percentage: row.get(6)?,
        notes: row.get(7)?,
        default_pipeline_stages,
        status: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

impl Database {
    // ─────────────────────────────────────────────────────────────
    // Client Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_client(&self, client: &NewClient) -> Result<Client> {
        let id = super::new_uuid_v7();
        let conn = self.write_conn();
        conn.execute(
            r#"
            INSERT INTO clients (id, name, website, contact_name, contact_email, contact_phone, fee_percentage, notes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
            params![
                &id,
                client.name,
                client.website,
                client.contact_name,
                client.contact_email,
                client.contact_phone,
                client.fee_percentage,
                client.notes,
            ],
        )?;

        drop(conn);
        self.get_client(&id)?
            .context("Newly created client not found")
    }

    pub fn get_client(&self, id: &str) -> Result<Option<Client>> {
        let conn = self.read_conn();
        let sql = format!("SELECT {CLIENT_COLS} FROM clients WHERE id = ?1");
        let mut stmt = conn.prepare(&sql)?;
        let client = stmt.query_row(params![id], map_client_row).optional()?;
        Ok(client)
    }

    fn list_clients_by_status(&self, status: &str) -> Result<Vec<Client>> {
        let conn = self.read_conn();
        let sql = format!(
            "SELECT {CLIENT_COLS} FROM clients WHERE status = ?1 ORDER BY name ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let clients = stmt
            .query_map(params![status], map_client_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(clients)
    }

    pub fn list_clients(&self) -> Result<Vec<Client>> {
        self.list_clients_by_status("active")
    }

    pub fn list_archived_clients(&self) -> Result<Vec<Client>> {
        self.list_clients_by_status("archived")
    }

    pub fn update_client(&self, id: &str, patch: &UpdateClient) -> Result<Client> {
        let conn = self.write_conn();
        let affected = conn.execute(
            r#"
            UPDATE clients
            SET name = ?1,
                website = ?2,
                contact_name = ?3,
                contact_email = ?4,
                contact_phone = ?5,
                fee_percentage = ?6,
                notes = ?7,
                status = COALESCE(?8, status),
                updated_at = CURRENT_TIMESTAMP
            WHERE id = ?9
            "#,
            params![
                patch.name.trim(),
                patch.website,
                patch.contact_name,
                patch.contact_email,
                patch.contact_phone,
                patch.fee_percentage,
                patch.notes,
                patch.status,
                id,
            ],
        )?;

        if affected == 0 {
            anyhow::bail!("Client {} not found", id);
        }

        drop(conn);
        self.get_client(id)?
            .context("Updated client not found")
    }

    pub fn delete_client(&self, id: &str) -> Result<Vec<String>> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let attachment_paths: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT ja.file_path FROM job_attachments ja JOIN jobs j ON ja.job_id = j.id WHERE j.client_id = ?1",
            )?;
            let paths = stmt
                .query_map(params![id], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            paths
        };
        let affected = tx.execute("DELETE FROM clients WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Client {} not found", id);
        }
        tx.commit()?;
        Ok(attachment_paths)
    }
}
