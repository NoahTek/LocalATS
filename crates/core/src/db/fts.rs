use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

use super::Database;
use crate::services::resume::{normalize_for_search, strip_markdown};

impl Database {
    pub(crate) fn sync_candidate_fts_conn(
        conn: &Connection,
        candidate_profile_id: &str,
    ) -> Result<()> {
        type FtsProfileRow = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let row: Option<FtsProfileRow> = conn
            .query_row(
                r#"
                SELECT first_name, last_name, email, current_title, tags, deleted_at
                FROM candidate_profiles WHERE id = ?1
                "#,
                params![candidate_profile_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?;

        let Some((first_name, last_name, email, current_title, tags, deleted_at)) = row else {
            conn.execute(
                "DELETE FROM candidate_search_fts WHERE candidate_profile_id = ?1",
                params![candidate_profile_id],
            )?;
            return Ok(());
        };

        if deleted_at.is_some() {
            conn.execute(
                "DELETE FROM candidate_search_fts WHERE candidate_profile_id = ?1",
                params![candidate_profile_id],
            )?;
            return Ok(());
        }

        let raw_resume_text: Option<String> = conn
            .query_row(
                r#"
                SELECT raw_text FROM candidate_resumes
                WHERE candidate_profile_id = ?1 AND deleted_at IS NULL
                ORDER BY uploaded_at DESC, id DESC
                LIMIT 1
                "#,
                params![candidate_profile_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();

        let full_name = format!("{} {}", first_name, last_name).trim().to_string();
        let norm_title = normalize_for_search(current_title.as_deref().unwrap_or(""));
        let norm_tags = normalize_for_search(tags.as_deref().unwrap_or(""));
        let plain_resume = strip_markdown(raw_resume_text.as_deref().unwrap_or(""));
        let norm_resume = normalize_for_search(&plain_resume);

        conn.execute(
            "DELETE FROM candidate_search_fts WHERE candidate_profile_id = ?1",
            params![candidate_profile_id],
        )?;
        conn.execute(
            r#"
            INSERT INTO candidate_search_fts (candidate_profile_id, full_name, email, current_title, tags, resume_text)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
            params![
                candidate_profile_id,
                full_name,
                email.unwrap_or_default(),
                norm_title,
                norm_tags,
                norm_resume,
            ],
        )?;
        Ok(())
    }
}
