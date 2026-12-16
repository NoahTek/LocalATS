use anyhow::Result;
use rusqlite::params;

use crate::db::Database;
use crate::models::{CandidatePoolEntry, CandidateProfile};
use crate::services::resume::normalize_for_search;

use super::map_candidate_profile_row;

#[derive(Debug, Clone, PartialEq, Eq)]
enum FtsToken {
    Term(String),
    And,
    Or,
    Not,
    LParen,
    RParen,
}

impl Database {
    pub fn build_fts_query(raw: &str) -> Option<String> {
        let mut tokens = Vec::new();
        let mut rest = raw.trim();
        let mut can_start_negation = true;

        while !rest.is_empty() {
            let trimmed = rest.trim_start();
            if trimmed.len() != rest.len() {
                can_start_negation = true;
            }
            rest = trimmed;
            if rest.is_empty() {
                break;
            }

            if let Some(after) = rest.strip_prefix('(') {
                tokens.push(FtsToken::LParen);
                rest = after;
                can_start_negation = true;
                continue;
            }

            if let Some(after) = rest.strip_prefix(')') {
                tokens.push(FtsToken::RParen);
                rest = after;
                can_start_negation = false;
                continue;
            }

            if let Some(after_open) = rest.strip_prefix('"') {
                if let Some(close_idx) = after_open.find('"') {
                    let phrase_raw = &after_open[..close_idx];
                    let norm = normalize_for_search(phrase_raw)
                        .chars()
                        .map(|c| {
                            if c.is_alphanumeric() || c == ' ' || c == '_' {
                                c
                            } else {
                                ' '
                            }
                        })
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !norm.is_empty() {
                        tokens.push(FtsToken::Term(format!("\"{norm}\"")));
                    }
                    rest = &after_open[close_idx + 1..];
                    can_start_negation = false;
                    continue;
                }
                // Unclosed quote: treat the remainder as unquoted tokens so the loop always advances
                rest = after_open;
                can_start_negation = true;
                continue;
            }

            if let Some(after_dash) = rest.strip_prefix('-') {
                if can_start_negation
                    && !after_dash.is_empty()
                    && !after_dash.starts_with(char::is_whitespace)
                {
                    tokens.push(FtsToken::Not);
                }
                rest = after_dash;
                can_start_negation = true;
                continue;
            }

            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '"' | '-'))
                .unwrap_or(rest.len());
            let word = &rest[..end];
            rest = &rest[end..];
            can_start_negation = false;

            match word {
                "AND" => tokens.push(FtsToken::And),
                "OR" => tokens.push(FtsToken::Or),
                "NOT" => tokens.push(FtsToken::Not),
                _ => {
                    let norm = normalize_for_search(word)
                        .chars()
                        .map(|c| {
                            if c.is_alphanumeric() || c == ' ' || c == '_' {
                                c
                            } else {
                                ' '
                            }
                        })
                        .collect::<String>();
                    for tok in norm.split_whitespace() {
                        tokens.push(FtsToken::Term(format!("{tok}*")));
                    }
                }
            }
        }

        // Balance parentheses: drop unmatched ')' and close unclosed '(' at the end.
        let mut balanced = Vec::with_capacity(tokens.len());
        let mut open_parens = 0usize;
        for tok in tokens {
            match tok {
                FtsToken::LParen => {
                    open_parens += 1;
                    balanced.push(tok);
                }
                FtsToken::RParen => {
                    if open_parens > 0 {
                        open_parens -= 1;
                        balanced.push(tok);
                    }
                }
                _ => balanced.push(tok),
            }
        }
        for _ in 0..open_parens {
            balanced.push(FtsToken::RParen);
        }

        // Repair operator placement and remove empty parens until stable.
        let mut current = balanced;
        loop {
            let prev_len = current.len();

            // Collapse `AND NOT` -> `NOT` since FTS5 `NOT` is binary and rejects `AND NOT`.
            let mut collapsed = Vec::with_capacity(current.len());
            let mut i = 0;
            while i < current.len() {
                if i + 1 < current.len()
                    && current[i] == FtsToken::And
                    && current[i + 1] == FtsToken::Not
                {
                    collapsed.push(FtsToken::Not);
                    i += 2;
                } else {
                    collapsed.push(current[i].clone());
                    i += 1;
                }
            }

            let mut out = Vec::with_capacity(collapsed.len());
            for tok in collapsed {
                match tok {
                    FtsToken::LParen => out.push(FtsToken::LParen),
                    FtsToken::RParen => {
                        while matches!(
                            out.last(),
                            Some(FtsToken::And | FtsToken::Or | FtsToken::Not)
                        ) {
                            out.pop();
                        }
                        if out.last() == Some(&FtsToken::LParen) {
                            out.pop();
                        } else {
                            out.push(FtsToken::RParen);
                        }
                    }
                    FtsToken::And | FtsToken::Or | FtsToken::Not => {
                        if out.is_empty()
                            || matches!(
                                out.last(),
                                Some(
                                    FtsToken::LParen
                                        | FtsToken::And
                                        | FtsToken::Or
                                        | FtsToken::Not
                                )
                            )
                        {
                            continue;
                        }
                        out.push(tok);
                    }
                    FtsToken::Term(_) => out.push(tok),
                }
            }

            while matches!(
                out.last(),
                Some(FtsToken::And | FtsToken::Or | FtsToken::Not)
            ) {
                out.pop();
            }

            current = out;
            if current.len() == prev_len {
                break;
            }
        }

        if current.is_empty() {
            return None;
        }

        // FTS5 requires explicit `AND` around parenthesized groups (`A (B)` or `(A) B` is a syntax error).
        let mut with_explicit_and = Vec::with_capacity(current.len());
        for tok in current {
            let needs_and = matches!(
                (with_explicit_and.last(), &tok),
                (Some(FtsToken::Term(_)), FtsToken::LParen)
                    | (Some(FtsToken::RParen), FtsToken::Term(_))
                    | (Some(FtsToken::RParen), FtsToken::LParen)
            );
            if needs_and {
                with_explicit_and.push(FtsToken::And);
            }
            with_explicit_and.push(tok);
        }

        let mut formatted = String::new();
        for (i, tok) in with_explicit_and.iter().enumerate() {
            let s = match tok {
                FtsToken::Term(t) => t.as_str(),
                FtsToken::And => "AND",
                FtsToken::Or => "OR",
                FtsToken::Not => "NOT",
                FtsToken::LParen => "(",
                FtsToken::RParen => ")",
            };
            if i > 0
                && !matches!(with_explicit_and[i - 1], FtsToken::LParen)
                && !matches!(tok, FtsToken::RParen)
            {
                formatted.push(' ');
            }
            formatted.push_str(s);
        }

        Some(formatted)
    }

    pub fn search_candidates_fts(&self, query: &str, limit: usize) -> Result<Vec<CandidateProfile>> {
        let Some(fts_query) = Self::build_fts_query(query) else {
            return self.list_candidate_profiles(None);
        };

        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url,
                   p.current_company, p.current_title, p.source, p.tags, p.notes,
                   p.created_at, p.updated_at, p.location, p.highest_education, p.educations_json,
                   p.total_experience_years, p.experiences_json, p.additional_links_json, p.certifications_json, p.languages_json, p.status
            FROM candidate_search_fts f
            JOIN candidate_profiles p ON f.candidate_profile_id = p.id
            WHERE candidate_search_fts MATCH ?1
              AND p.status = 'active'
            ORDER BY rank
            LIMIT ?2
            "#,
        )?;

        let profiles = stmt
            .query_map(params![fts_query, limit as i64], map_candidate_profile_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(profiles)
    }

    /// Query the Talent Pool with optional FTS5 search, source filter, status filter, CV snippet previews, and submission counts.
    pub fn query_talent_pool(
        &self,
        query: &str,
        source_filter: Option<&str>,
        limit: usize,
        status_filter: Option<&str>,
    ) -> Result<Vec<CandidatePoolEntry>> {
        let target_status = match status_filter {
            Some("archived") => "archived",
            _ => "active",
        };
        let fts_query_opt = Self::build_fts_query(query);
        let conn = self.read_conn();

        let Some(fts_query) = fts_query_opt else {
            let mut entries = Vec::new();
            if let Some(src) = source_filter {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url,
                           p.current_company, p.current_title, p.source, p.tags, p.notes,
                           p.created_at, p.updated_at, p.location, p.highest_education, p.educations_json,
                           p.total_experience_years, p.experiences_json, p.additional_links_json, p.certifications_json, p.languages_json, p.status,
                           (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id) AS sub_count
                    FROM candidate_profiles p
                    WHERE p.source = ?1 AND p.status = ?2
                    ORDER BY p.created_at DESC
                    LIMIT ?3
                    "#,
                )?;
                let rows = stmt.query_map(params![src, target_status, limit as i64], |row| {
                    Ok(CandidatePoolEntry {
                        profile: map_candidate_profile_row(row)?,
                        cv_snippet: None,
                        submission_count: row.get(22)?,
                    })
                })?;
                for r in rows {
                    entries.push(r?);
                }
            } else {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url,
                           p.current_company, p.current_title, p.source, p.tags, p.notes,
                           p.created_at, p.updated_at, p.location, p.highest_education, p.educations_json,
                           p.total_experience_years, p.experiences_json, p.additional_links_json, p.certifications_json, p.languages_json, p.status,
                           (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id) AS sub_count
                    FROM candidate_profiles p
                    WHERE p.status = ?1
                    ORDER BY p.created_at DESC
                    LIMIT ?2
                    "#,
                )?;
                let rows = stmt.query_map(params![target_status, limit as i64], |row| {
                    Ok(CandidatePoolEntry {
                        profile: map_candidate_profile_row(row)?,
                        cv_snippet: None,
                        submission_count: row.get(22)?,
                    })
                })?;
                for r in rows {
                    entries.push(r?);
                }
            }
            return Ok(entries);
        };

        let mut stmt = conn.prepare(
            r#"
            SELECT p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url,
                   p.current_company, p.current_title, p.source, p.tags, p.notes,
                   p.created_at, p.updated_at, p.location, p.highest_education, p.educations_json,
                   p.total_experience_years, p.experiences_json, p.additional_links_json, p.certifications_json, p.languages_json, p.status,
                   snippet(candidate_search_fts, 5, '[[', ']]', '...', 16) AS cv_snippet,
                   (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id) AS sub_count
            FROM candidate_search_fts f
            JOIN candidate_profiles p ON f.candidate_profile_id = p.id
            WHERE candidate_search_fts MATCH ?1
              AND (?2 IS NULL OR p.source = ?2)
              AND p.status = ?3
            ORDER BY rank
            LIMIT ?4
            "#,
        )?;

        let entries = stmt
            .query_map(params![fts_query, source_filter, target_status, limit as i64], |row| {
                let raw_snip: Option<String> = row.get(22)?;
                let cv_snippet = raw_snip.filter(|s| s.contains("[[") && s.contains("]]"));
                Ok(CandidatePoolEntry {
                    profile: map_candidate_profile_row(row)?,
                    cv_snippet,
                    submission_count: row.get(23)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NewCandidateProfile;

    #[test]
    fn test_build_fts_query_boolean_and_edge_cases() {
        assert_eq!(Database::build_fts_query(""), None);
        assert_eq!(Database::build_fts_query("   () AND OR  "), None);
        assert_eq!(
            Database::build_fts_query("rust python"),
            Some("rust* python*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust OR python"),
            Some("rust* OR python*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("(rust OR golang) AND (k8s OR kubernetes) NOT intern"),
            Some("(rust* OR golang*) AND (k8s* OR kubernetes*) NOT intern*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust AND NOT intern"),
            Some("rust* NOT intern*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust -intern -\"junior dev\""),
            Some("rust* NOT intern* NOT \"junior dev\"".to_string())
        );
        assert_eq!(
            Database::build_fts_query("\"C++\" OR .NET"),
            Some("\"cplusplus\" OR dotnet*".to_string())
        );
        // Malformed queries still produce valid FTS5 syntax
        assert_eq!(
            Database::build_fts_query("NOT rust"),
            Some("rust*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("(rust OR"),
            Some("(rust*)".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust AND OR python"),
            Some("rust* AND python*".to_string())
        );
    }

    #[test]
    fn test_query_talent_pool_boolean_search() -> Result<()> {
        let db = Database::open_in_memory()?;

        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Alice".into(),
            last_name: "Smith".into(),
            email: Some("alice@example.com".into()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Senior Rust Engineer".into()),
            source: None,
            tags: Some("rust, kubernetes".into()),
            notes: None,
            ..Default::default()
        })?;

        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Bob".into(),
            last_name: "Jones".into(),
            email: Some("bob@example.com".into()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Golang Intern".into()),
            source: None,
            tags: Some("golang, kubernetes".into()),
            notes: None,
            ..Default::default()
        })?;

        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Carol".into(),
            last_name: "Lee".into(),
            email: Some("carol@example.com".into()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Staff Python Engineer".into()),
            source: None,
            tags: Some("python".into()),
            notes: None,
            ..Default::default()
        })?;

        // OR + grouping + NOT
        let hits = db.query_talent_pool("(rust OR golang) AND kubernetes NOT intern", None, 20, None)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].profile.first_name, "Alice");

        // Shorthand -term + AND NOT
        let hits2 = db.query_talent_pool("(rust OR golang) -intern", None, 20, None)?;
        assert_eq!(hits2.len(), 1);
        assert_eq!(hits2[0].profile.first_name, "Alice");

        // OR without NOT matches both Alice and Bob
        let hits3 = db.query_talent_pool("rust OR golang", None, 20, None)?;
        assert_eq!(hits3.len(), 2);

        // Quoted phrase
        let hits4 = db.query_talent_pool("\"Staff Python\"", None, 20, None)?;
        assert_eq!(hits4.len(), 1);
        assert_eq!(hits4[0].profile.first_name, "Carol");

        // Malformed query should not error
        let hits5 = db.query_talent_pool("(rust OR", None, 20, None)?;
        assert_eq!(hits5.len(), 1);

        Ok(())
    }
}
