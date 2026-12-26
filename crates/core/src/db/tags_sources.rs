use std::collections::HashSet;

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{CandidateSource, TagRecord};

use super::Database;

impl Database {
    pub fn list_candidate_sources(&self) -> Result<Vec<CandidateSource>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE deleted_at IS NULL ORDER BY is_default DESC, label ASC",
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
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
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
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO candidate_sources (id, key, label, is_default, created_at, updated_at) VALUES (?1, ?2, ?3, 0, ?4, ?4)",
            params![&id, key, trimmed, &now],
        )?;
        let source = conn.query_row(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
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

        let now = super::now_sync_timestamp();
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let old_key: String = tx
            .query_row(
                "SELECT key FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| row.get(0),
            )
            .with_context(|| format!("Candidate source {} not found", id))?;

        tx.execute(
            "UPDATE candidate_sources SET key = ?1, label = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL",
            params![new_key, trimmed, &now, id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateSources,
            id,
        )?;
        if old_key != new_key {
            tx.execute(
                "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_profiles WHERE (source_id = ?2 OR source = ?3) AND deleted_at IS NULL)",
                params![crate::models::SyncTable::CandidateProfiles.as_str(), id, old_key],
            )?;
            tx.execute(
                "UPDATE candidate_profiles SET source = ?1, updated_at = ?2, sync_seq = 0 WHERE (source_id = ?3 OR source = ?4) AND deleted_at IS NULL",
                params![new_key, &now, id, old_key],
            )?;
        }
        let updated = tx.query_row(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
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
        let now = super::now_sync_timestamp();
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let key: String = tx
            .query_row(
                "SELECT key FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| row.get(0),
            )
            .with_context(|| format!("Candidate source {} not found", id))?;
        if key == "direct" {
            anyhow::bail!("The default 'Direct' source cannot be deleted");
        }
        let direct_id: Option<String> = tx
            .query_row(
                "SELECT id FROM candidate_sources WHERE key = 'direct' AND deleted_at IS NULL",
                [],
                |row| row.get(0),
            )
            .ok();
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_profiles WHERE (source_id = ?2 OR source = ?3) AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CandidateProfiles.as_str(), id, key],
        )?;
        tx.execute(
            "UPDATE candidate_profiles SET source_id = ?1, source = 'direct', updated_at = ?2, sync_seq = 0 WHERE (source_id = ?3 OR source = ?4) AND deleted_at IS NULL",
            params![direct_id, &now, id, key],
        )?;
        tx.execute(
            "UPDATE candidate_sources SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateSources,
            id,
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn sync_candidate_tags_from_profile_conn(
        conn: &Connection,
        candidate_id: &str,
    ) -> Result<()> {
        let now = super::now_sync_timestamp();
        let tags_raw: Option<String> = conn
            .query_row(
                "SELECT tags FROM candidate_profiles WHERE id = ?1 AND deleted_at IS NULL",
                params![candidate_id],
                |row| row.get(0),
            )
            .ok()
            .flatten();

        let mut desired_tag_ids: HashSet<String> = HashSet::new();
        if let Some(raw) = tags_raw {
            for part in raw.split(',') {
                let tag_name = part.trim();
                if tag_name.is_empty() {
                    continue;
                }
                let existing_tag: Option<String> = conn
                    .query_row(
                        "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL",
                        params![tag_name],
                        |row| row.get(0),
                    )
                    .optional()?;
                let tag_id = if let Some(id) = existing_tag {
                    id
                } else {
                    let new_id = super::new_uuid_v7();
                    conn.execute(
                        "INSERT INTO tags (id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                        params![&new_id, tag_name, &now],
                    )?;
                    new_id
                };
                desired_tag_ids.insert(tag_id);
            }
        }

        let existing_links: Vec<(String, Option<String>)> = {
            let mut stmt = conn.prepare(
                "SELECT tag_id, deleted_at FROM candidate_tags WHERE candidate_profile_id = ?1",
            )?;
            let rows = stmt.query_map(params![candidate_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let mut existing_map = std::collections::HashMap::with_capacity(existing_links.len());
        for (tag_id, deleted_at) in existing_links {
            if !desired_tag_ids.contains(&tag_id) && deleted_at.is_none() {
                conn.execute(
                    "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND tag_id = ?3 AND deleted_at IS NULL",
                    params![&now, candidate_id, &tag_id],
                )?;
                super::sync::clear_sync_conflict_for_row(
                    conn,
                    crate::models::SyncTable::CandidateTags,
                    &format!("{candidate_id}:{tag_id}"),
                )?;
            }
            existing_map.insert(tag_id, deleted_at);
        }

        for tag_id in desired_tag_ids {
            match existing_map.get(&tag_id) {
                Some(Some(_)) => {
                    conn.execute(
                        "UPDATE candidate_tags SET deleted_at = NULL, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND tag_id = ?3",
                        params![&now, candidate_id, &tag_id],
                    )?;
                    super::sync::clear_sync_conflict_for_row(
                        conn,
                        crate::models::SyncTable::CandidateTags,
                        &format!("{candidate_id}:{tag_id}"),
                    )?;
                }
                Some(None) => {}
                None => {
                    conn.execute(
                        "INSERT INTO candidate_tags (candidate_profile_id, tag_id, updated_at) VALUES (?1, ?2, ?3)",
                        params![candidate_id, &tag_id, &now],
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
              AND ct.deleted_at IS NULL
              AND t.deleted_at IS NULL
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
                "SELECT tags FROM candidate_profiles WHERE id = ?1 AND deleted_at IS NULL",
                params![candidate_id],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        if prev_csv == csv {
            return Ok(());
        }
        let now = super::now_sync_timestamp();
        conn.execute(
            "UPDATE candidate_profiles SET tags = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
            params![csv, &now, candidate_id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            conn,
            crate::models::SyncTable::CandidateProfiles,
            candidate_id,
        )?;
        Self::sync_candidate_fts_conn(conn, candidate_id)?;
        Ok(())
    }

    pub fn list_tags(&self) -> Result<Vec<TagRecord>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT t.id, t.name, COUNT(cp.id) AS candidate_count, t.created_at
            FROM tags t
            LEFT JOIN candidate_tags ct ON ct.tag_id = t.id AND ct.deleted_at IS NULL
            LEFT JOIN candidate_profiles cp ON cp.id = ct.candidate_profile_id AND cp.deleted_at IS NULL
            WHERE t.deleted_at IS NULL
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
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn create_tag(&self, name: &str) -> Result<TagRecord> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Tag name cannot be empty");
        }
        let id = super::new_uuid_v7();
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO tags (id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![&id, trimmed, &now],
        )?;
        let tag = conn.query_row(
            "SELECT id, name, 0, created_at FROM tags WHERE id = ?1 AND deleted_at IS NULL",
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
        let now = super::now_sync_timestamp();
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "UPDATE tags SET name = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
            params![trimmed, &now, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Tag {} not found", id);
        }
        super::sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::Tags, id)?;

        let candidate_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1 AND deleted_at IS NULL",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for cid in &candidate_ids {
            Self::rebuild_candidate_tags_csv_conn(&tx, cid)?;
        }

        let updated = tx.query_row(
            r#"
            SELECT t.id, t.name, COUNT(cp.id) AS candidate_count, t.created_at
            FROM tags t
            LEFT JOIN candidate_tags ct ON ct.tag_id = t.id AND ct.deleted_at IS NULL
            LEFT JOIN candidate_profiles cp ON cp.id = ct.candidate_profile_id AND cp.deleted_at IS NULL
            WHERE t.id = ?1 AND t.deleted_at IS NULL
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
        let now = super::now_sync_timestamp();
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let candidate_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1 AND deleted_at IS NULL",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let affected = tx.execute(
            "UPDATE tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Tag {} not found", id);
        }
        super::sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::Tags, id)?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT candidate_profile_id || ':' || tag_id FROM candidate_tags WHERE tag_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CandidateTags.as_str(), id],
        )?;
        tx.execute(
            "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE tag_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        for cid in &candidate_ids {
            Self::rebuild_candidate_tags_csv_conn(&tx, cid)?;
        }
        tx.commit()?;
        Ok(())
    }
}
