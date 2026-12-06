use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

use crate::models::{Client, NewClient, UpdateClient};

use super::Database;

impl Database {
    // ─────────────────────────────────────────────────────────────
    // Client Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_client(&self, client: &NewClient) -> Result<Client> {
        let conn = self.write_conn();
        conn.execute(
            r#"
            INSERT INTO clients (name, website, contact_name, contact_email, contact_phone, fee_percentage, notes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                client.name,
                client.website,
                client.contact_name,
                client.contact_email,
                client.contact_phone,
                client.fee_percentage,
                client.notes,
            ],
        )?;

        let id = conn.last_insert_rowid();
        drop(conn);
        self.get_client(id)?
            .context("Newly created client not found")
    }

    pub fn get_client(&self, id: i64) -> Result<Option<Client>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at
            FROM clients WHERE id = ?1
            "#,
        )?;

        let client = stmt.query_row(params![id], |row| {
            let default_stages_json: Option<String> = row.get(8)?;
            let default_pipeline_stages = default_stages_json
                .and_then(|s| serde_json::from_str(&s).ok());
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
        }).optional()?;

        Ok(client)
    }

    pub fn list_clients(&self) -> Result<Vec<Client>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at
            FROM clients
            WHERE status = 'active'
            ORDER BY name ASC
            "#,
        )?;

        let clients = stmt.query_map([], |row| {
            let default_stages_json: Option<String> = row.get(8)?;
            let default_pipeline_stages = default_stages_json
                .and_then(|s| serde_json::from_str(&s).ok());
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
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(clients)
    }

    pub fn list_archived_clients(&self) -> Result<Vec<Client>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at
            FROM clients
            WHERE status = 'archived'
            ORDER BY name ASC
            "#,
        )?;

        let clients = stmt.query_map([], |row| {
            let default_stages_json: Option<String> = row.get(8)?;
            let default_pipeline_stages = default_stages_json
                .and_then(|s| serde_json::from_str(&s).ok());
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
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(clients)
    }

    pub fn update_client(&self, id: i64, patch: &UpdateClient) -> Result<Client> {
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

    pub fn delete_client(&self, id: i64) -> Result<()> {
        let conn = self.write_conn();
        let affected = conn.execute("DELETE FROM clients WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Client {} not found", id);
        }
        Ok(())
    }
}
