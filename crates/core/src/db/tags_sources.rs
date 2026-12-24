use anyhow::{Context, Result};
use rusqlite::{params, Connection};

use crate::models::{CandidateSource, TagRecord};

use super::Database;

impl Database {
    pub fn list_candidate_sources(&self) -> Result<Vec<CandidateSource>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources ORDER BY is_default DESC, label ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CandidateSource {
                id: row.get(0)?,
                key: row.get(1)?,
                label: row.get(2)?,
                is_default: row.get::<_, i64>(3)? != 0,
                created_at: row.get(4)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn create_candidate_source(&self, label: &str) -> Result<CandidateSource> {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Source label cannot be empty");
        }
        let key: String = trimmed
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if key.is_empty() {
            anyhow::bail!("Source label must contain alphanumeric characters");
        }

        let id = super::new_uuid_v7();
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO candidate_sources (id, key, label, is_default) VALUES (?1, ?2, ?3, 0)",
            params![&id, key, trimmed],
        )?;
        let source = conn.query_row(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE id = ?1",
            params![&id],
            |row| {
                Ok(CandidateSource {
                    id: row.get(0)?,
                    key: row.get(1)?,
                    label: row.get(2)?,
                    is_default: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        Ok(source)
    }

    pub fn update_candidate_source(&self, id: &str, label: &str) -> Result<CandidateSource> {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Source label cannot be empty");
        }
        let new_key: String = trimmed
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if new_key.is_empty() {
            anyhow::bail!("Source label must contain alphanumeric characters");
        }

        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let old_key: String = tx
            .query_row(
                "SELECT key FROM candidate_sources WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .with_context(|| format!("Candidate source {} not found", id))?;

        tx.execute(
            "UPDATE candidate_sources SET key = ?1, label = ?2, updated_at = CURRENT_TIMESTAMP WHERE id = ?3",
            params![new_key, trimmed, id],
        )?;
        if old_key != new_key {
            tx.execute(
                "UPDATE candidate_profiles SET source = ?1, updated_at = CURRENT_TIMESTAMP WHERE source_id = ?2 OR source = ?3",
                params![new_key, id, old_key],
            )?;
        }
        let updated = tx.query_row(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE id = ?1",
            params![id],
            |row| {
                Ok(CandidateSource {
                    id: row.get(0)?,
                    key: row.get(1)?,
                    label: row.get(2)?,
                    is_default: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_candidate_source(&self, id: &str) -> Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let key: String = tx
            .query_row(
                "SELECT key FROM candidate_sources WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .with_context(|| format!("Candidate source {} not found", id))?;
        if key == "direct" {
            anyhow::bail!("The default 'Direct' source cannot be deleted");
        }
        let direct_id: Option<String> = tx
            .query_row(
                "SELECT id FROM candidate_sources WHERE key = 'direct'",
                [],
                |row| row.get(0),
            )
            .ok();
        tx.execute(
            "UPDATE candidate_profiles SET source_id = ?1, source = 'direct', updated_at = CURRENT_TIMESTAMP WHERE source_id = ?2 OR source = ?3",
            params![direct_id, id, key],
        )?;
        tx.execute("DELETE FROM candidate_sources WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn sync_candidate_tags_from_profile_conn(conn: &Connection, candidate_id: &str) -> Result<()> {
        let tags_raw: Option<String> = conn
            .query_row(
                "SELECT tags FROM candidate_profiles WHERE id = ?1",
                params![candidate_id],
                |row| row.get(0),
            )
            .ok()
            .flatten();

        conn.execute(
            "DELETE FROM candidate_tags WHERE candidate_profile_id = ?1",
            params![candidate_id],
        )?;

        if let Some(raw) = tags_raw {
            for part in raw.split(',') {
                let tag_name = part.trim();
                if tag_name.is_empty() {
                    continue;
                }
                conn.execute(
                    "INSERT OR IGNORE INTO tags (id, name) VALUES (?1, ?2)",
                    params![super::new_uuid_v7(), tag_name],
                )?;
                if let Ok(tag_id) = conn.query_row(
                    "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE",
                    params![tag_name],
                    |row| row.get::<_, String>(0),
                ) {
                    conn.execute(
                        "INSERT OR IGNORE INTO candidate_tags (candidate_profile_id, tag_id) VALUES (?1, ?2)",
                        params![candidate_id, tag_id],
                    )?;
                }
            }
        }
        Ok(())
    }

    fn rebuild_candidate_tags_csv_conn(conn: &Connection, candidate_id: &str) -> Result<()> {
        let mut stmt = conn.prepare(
            r#"
            SELECT t.name
            FROM candidate_tags ct
            JOIN tags t ON t.id = ct.tag_id
            WHERE ct.candidate_profile_id = ?1
            ORDER BY t.name COLLATE NOCASE ASC
            "#,
        )?;
        let names: Vec<String> = stmt
            .query_map(params![candidate_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        let csv: Option<String> = if names.is_empty() {
            None
        } else {
            Some(names.join(", "))
        };
        let prev_csv: Option<String> = conn
            .query_row(
                "SELECT tags FROM candidate_profiles WHERE id = ?1",
                params![candidate_id],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        if prev_csv == csv {
            return Ok(());
        }
        conn.execute(
            "UPDATE candidate_profiles SET tags = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
            params![csv, candidate_id],
        )?;
        Self::sync_candidate_fts_conn(conn, candidate_id)?;
        Ok(())
    }

    pub fn list_tags(&self) -> Result<Vec<TagRecord>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT t.id, t.name, COUNT(ct.candidate_profile_id) AS candidate_count, t.created_at
            FROM tags t
            LEFT JOIN candidate_tags ct ON ct.tag_id = t.id
            GROUP BY t.id
            ORDER BY candidate_count DESC, t.name COLLATE NOCASE ASC
            "#,
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TagRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                candidate_count: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn create_tag(&self, name: &str) -> Result<TagRecord> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Tag name cannot be empty");
        }
        let id = super::new_uuid_v7();
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO tags (id, name) VALUES (?1, ?2)",
            params![&id, trimmed],
        )?;
        let tag = conn.query_row(
            "SELECT id, name, 0, created_at FROM tags WHERE id = ?1",
            params![&id],
            |row| {
                Ok(TagRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    candidate_count: row.get(2)?,
                    created_at: row.get(3)?,
                })
            },
        )?;
        Ok(tag)
    }

    pub fn update_tag(&self, id: &str, name: &str) -> Result<TagRecord> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Tag name cannot be empty");
        }
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "UPDATE tags SET name = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
            params![trimmed, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Tag {} not found", id);
        }

        let candidate_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for cid in &candidate_ids {
            Self::rebuild_candidate_tags_csv_conn(&tx, cid)?;
        }

        let updated = tx.query_row(
            r#"
            SELECT t.id, t.name, COUNT(ct.candidate_profile_id) AS candidate_count, t.created_at
            FROM tags t
            LEFT JOIN candidate_tags ct ON ct.tag_id = t.id
            WHERE t.id = ?1
            GROUP BY t.id
            "#,
            params![id],
            |row| {
                Ok(TagRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    candidate_count: row.get(2)?,
                    created_at: row.get(3)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_tag(&self, id: &str) -> Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let candidate_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let affected = tx.execute("DELETE FROM tags WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Tag {} not found", id);
        }
        for cid in &candidate_ids {
            Self::rebuild_candidate_tags_csv_conn(&tx, cid)?;
        }
        tx.commit()?;
        Ok(())
    }
}
