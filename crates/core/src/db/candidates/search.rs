use anyhow::Result;
use rusqlite::params;

use crate::db::Database;
use crate::models::{CandidatePoolEntry, CandidateProfile};
use crate::services::resume::normalize_for_search;

use super::{map_candidate_profile_row, CANDIDATE_PROFILE_P_COLS};

const MAX_FTS_QUERY_BYTES: usize = 1024;
const MAX_FTS_QUERY_TOKENS: usize = 64;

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
        let trimmed_raw = raw.trim();
        let mut rest = if trimmed_raw.len() > MAX_FTS_QUERY_BYTES {
            let mut end = MAX_FTS_QUERY_BYTES;
            while end > 0 && !trimmed_raw.is_char_boundary(end) {
                end -= 1;
            }
            &trimmed_raw[..end]
        } else {
            trimmed_raw
        };
        let mut can_start_negation = true;

        while !rest.is_empty() && tokens.len() < MAX_FTS_QUERY_TOKENS {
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
                "NEAR" => tokens.push(FtsToken::Term("\"near\"".to_string())),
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
                        if tokens.len() >= MAX_FTS_QUERY_TOKENS {
                            break;
                        }
                        // FTS5 treats uppercase AND/OR/NOT/NEAR as operators even with trailing `*`.
                        // Preserve case for normal terms, but lowercase reserved keywords so
                        // punctuated queries like `java/AND` stay valid prefix terms.
                        if matches!(tok, "AND" | "OR" | "NOT" | "NEAR") {
                            tokens.push(FtsToken::Term(format!("{}*", tok.to_lowercase())));
                        } else {
                            tokens.push(FtsToken::Term(format!("{tok}*")));
                        }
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
            let mut i = 0;
            while i < collapsed.len() {
                let tok = collapsed[i].clone();
                match tok {
                    FtsToken::LParen => {
                        out.push(FtsToken::LParen);
                        i += 1;
                    }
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
                        i += 1;
                    }
                    FtsToken::Not => {
                        if out.is_empty()
                            || matches!(
                                out.last(),
                                Some(
                                    FtsToken::LParen | FtsToken::And | FtsToken::Or | FtsToken::Not
                                )
                            )
                        {
                            // FTS5 `NOT` is strictly binary; do not drop only `NOT` and invert
                            // the negated operand into a positive match. Skip `NOT` and its operand.
                            i += 1;
                            match collapsed.get(i) {
                                Some(FtsToken::Term(_)) => {
                                    i += 1;
                                }
                                Some(FtsToken::LParen) => {
                                    let mut depth = 0usize;
                                    while i < collapsed.len() {
                                        match collapsed[i] {
                                            FtsToken::LParen => depth += 1,
                                            FtsToken::RParen => {
                                                depth -= 1;
                                                if depth == 0 {
                                                    i += 1;
                                                    break;
                                                }
                                            }
                                            _ => {}
                                        }
                                        i += 1;
                                    }
                                }
                                _ => {}
                            }
                            continue;
                        }
                        out.push(tok);
                        i += 1;
                    }
                    FtsToken::And | FtsToken::Or => {
                        if out.is_empty()
                            || matches!(
                                out.last(),
                                Some(
                                    FtsToken::LParen | FtsToken::And | FtsToken::Or | FtsToken::Not
                                )
                            )
                        {
                            i += 1;
                            continue;
                        }
                        out.push(tok);
                        i += 1;
                    }
                    FtsToken::Term(_) => {
                        out.push(tok);
                        i += 1;
                    }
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

    pub fn search_candidates_fts(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CandidateProfile>> {
        let limit_i64 = limit.min(i64::MAX as usize) as i64;
        let conn = self.try_read_conn()?;
        let Some(fts_query) = Self::build_fts_query(query) else {
            let sql = format!(
                r#"
                SELECT {CANDIDATE_PROFILE_P_COLS}
                FROM candidate_profiles p
                WHERE p.status = 'active' AND p.deleted_at IS NULL
                ORDER BY p.created_at DESC, p.id DESC
                LIMIT ?1 OFFSET 0
                "#
            );
            let mut stmt = conn.prepare(&sql)?;
            let profiles = stmt
                .query_map(params![limit_i64], map_candidate_profile_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(profiles);
        };

        let sql = format!(
            r#"
            SELECT {CANDIDATE_PROFILE_P_COLS}
            FROM candidate_search_fts f
            JOIN candidate_profiles p ON f.candidate_profile_id = p.id
            WHERE candidate_search_fts MATCH ?1
              AND p.status = 'active'
              AND p.deleted_at IS NULL
            ORDER BY rank
            LIMIT ?2
            "#
        );
        let mut stmt = conn.prepare(&sql)?;

        let profiles = stmt
            .query_map(params![fts_query, limit_i64], map_candidate_profile_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(profiles)
    }

    /// Query the Talent Pool with optional FTS5 search, source filter, status filter, tag filter, CV snippet previews, and submission counts.
    pub fn query_talent_pool(
        &self,
        query: &str,
        source_filter: Option<&str>,
        limit: usize,
        status_filter: Option<&str>,
        tag_filter: Option<&str>,
    ) -> Result<Vec<CandidatePoolEntry>> {
        let (entries, _) = self.query_talent_pool_paged(
            query,
            source_filter,
            status_filter,
            tag_filter,
            limit,
            0,
        )?;
        Ok(entries)
    }

    /// Query the Talent Pool with SQL `LIMIT` + `OFFSET` pagination, returning `(entries, has_more)`.
    pub fn query_talent_pool_paged(
        &self,
        query: &str,
        source_filter: Option<&str>,
        status_filter: Option<&str>,
        tag_filter: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<CandidatePoolEntry>, bool)> {
        if limit == 0 {
            return Ok((Vec::new(), false));
        }

        let target_status = match status_filter {
            Some("archived") => "archived",
            _ => "active",
        };
        let normalized_tag = tag_filter.map(str::trim).filter(|s| !s.is_empty());
        let fetch_limit = limit.saturating_add(1).min(i64::MAX as usize) as i64;
        let offset_i64 = offset.min(i64::MAX as usize) as i64;
        let fts_query_opt = Self::build_fts_query(query);
        let conn = self.try_read_conn()?;

        let mut entries = if let Some(fts_query) = fts_query_opt {
            let sql = format!(
                r#"
                SELECT {CANDIDATE_PROFILE_P_COLS},
                       snippet(candidate_search_fts, 5, '[[', ']]', '...', 16) AS cv_snippet,
                       (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id AND a.deleted_at IS NULL) AS sub_count
                FROM candidate_search_fts f
                JOIN candidate_profiles p ON f.candidate_profile_id = p.id
                WHERE candidate_search_fts MATCH ?1
                  AND (?2 IS NULL OR p.source = ?2)
                  AND p.status = ?3
                  AND p.deleted_at IS NULL
                  AND (?4 IS NULL OR EXISTS (
                      SELECT 1
                      FROM candidate_tags ct
                      JOIN tags t ON t.id = ct.tag_id
                      WHERE ct.candidate_profile_id = p.id
                        AND ct.deleted_at IS NULL
                        AND t.deleted_at IS NULL
                        AND t.name = ?4 COLLATE NOCASE
                  ))
                ORDER BY rank
                LIMIT ?5 OFFSET ?6
                "#
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(
                params![
                    fts_query,
                    source_filter,
                    target_status,
                    normalized_tag,
                    fetch_limit,
                    offset_i64
                ],
                |row| {
                    let raw_snip: Option<String> = row.get(22)?;
                    let cv_snippet = raw_snip.filter(|s| s.contains("[[") && s.contains("]]"));
                    Ok(CandidatePoolEntry {
                        profile: map_candidate_profile_row(row)?,
                        cv_snippet,
                        submission_count: row.get(23)?,
                    })
                },
            )?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        } else if let Some(src) = source_filter {
            let sql = format!(
                r#"
                SELECT {CANDIDATE_PROFILE_P_COLS},
                       (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id AND a.deleted_at IS NULL) AS sub_count
                FROM candidate_profiles p
                WHERE p.source = ?1
                  AND p.status = ?2
                  AND p.deleted_at IS NULL
                  AND (?3 IS NULL OR EXISTS (
                      SELECT 1
                      FROM candidate_tags ct
                      JOIN tags t ON t.id = ct.tag_id
                      WHERE ct.candidate_profile_id = p.id
                        AND ct.deleted_at IS NULL
                        AND t.deleted_at IS NULL
                        AND t.name = ?3 COLLATE NOCASE
                  ))
                ORDER BY p.created_at DESC, p.id DESC
                LIMIT ?4 OFFSET ?5
                "#
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(
                params![src, target_status, normalized_tag, fetch_limit, offset_i64],
                |row| {
                    Ok(CandidatePoolEntry {
                        profile: map_candidate_profile_row(row)?,
                        cv_snippet: None,
                        submission_count: row.get(22)?,
                    })
                },
            )?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let sql = format!(
                r#"
                SELECT {CANDIDATE_PROFILE_P_COLS},
                       (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id AND a.deleted_at IS NULL) AS sub_count
                FROM candidate_profiles p
                WHERE p.status = ?1
                  AND p.deleted_at IS NULL
                  AND (?2 IS NULL OR EXISTS (
                      SELECT 1
                      FROM candidate_tags ct
                      JOIN tags t ON t.id = ct.tag_id
                      WHERE ct.candidate_profile_id = p.id
                        AND ct.deleted_at IS NULL
                        AND t.deleted_at IS NULL
                        AND t.name = ?2 COLLATE NOCASE
                  ))
                ORDER BY p.created_at DESC, p.id DESC
                LIMIT ?3 OFFSET ?4
                "#
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(
                params![target_status, normalized_tag, fetch_limit, offset_i64],
                |row| {
                    Ok(CandidatePoolEntry {
                        profile: map_candidate_profile_row(row)?,
                        cv_snippet: None,
                        submission_count: row.get(22)?,
                    })
                },
            )?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let has_more = entries.len() > limit;
        if has_more {
            entries.truncate(limit);
        }
        Ok((entries, has_more))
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
        // Invalid standalone/binary NOT placement must never drop only NOT and invert the query
        assert_eq!(Database::build_fts_query("NOT rust"), None);
        assert_eq!(Database::build_fts_query("-rust"), None);
        assert_eq!(Database::build_fts_query("NOT (rust OR golang)"), None);
        assert_eq!(Database::build_fts_query("(NOT rust)"), None);
        assert_eq!(Database::build_fts_query("NOT"), None);
        assert_eq!(
            Database::build_fts_query("rust OR NOT intern"),
            Some("rust*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust OR (NOT intern)"),
            Some("rust*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust NOT NOT intern"),
            Some("rust*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust NOT intern NOT junior"),
            Some("rust* NOT intern* NOT junior*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust NOT (intern OR junior)"),
            Some("rust* NOT (intern* OR junior*)".to_string())
        );
        assert_eq!(
            Database::build_fts_query("(rust OR"),
            Some("(rust*)".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust AND OR python"),
            Some("rust* AND python*".to_string())
        );
        // Normal boolean operators continue to be emitted as uppercase FTS5 operators
        assert_eq!(
            Database::build_fts_query("foo AND bar"),
            Some("foo* AND bar*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("foo OR bar"),
            Some("foo* OR bar*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("foo NOT bar"),
            Some("foo* NOT bar*".to_string())
        );
        // Punctuated uppercase keywords must be lowercased so FTS5 never rejects e.g. `AND*`
        assert_eq!(
            Database::build_fts_query("java/AND"),
            Some("java* and*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("foo.OR"),
            Some("foo* or*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("a,NOT,b"),
            Some("a* not* b*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("foo/NEAR"),
            Some("foo* near*".to_string())
        );
    }

    #[test]
    fn test_build_fts_query_enforces_length_and_token_caps() {
        let many_tokens = (0..120)
            .map(|i| format!("t{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let built = Database::build_fts_query(&many_tokens).expect("non-empty query");
        assert_eq!(built.split_whitespace().count(), MAX_FTS_QUERY_TOKENS);

        let long_unicode = format!("{}é{}", "a".repeat(MAX_FTS_QUERY_BYTES - 1), "z".repeat(50));
        let capped = Database::build_fts_query(&long_unicode).expect("capped unicode query");
        assert!(capped.len() <= MAX_FTS_QUERY_BYTES + 1);
    }

    #[test]
    fn test_search_candidates_fts_punctuated_boolean_keywords() -> Result<()> {
        let db = Database::open_in_memory()?;
        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Alice".into(),
            last_name: "Dev".into(),
            email: Some("alice.bool@example.com".into()),
            current_title: Some("Java and Rust Engineer".into()),
            ..Default::default()
        })?;
        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Bob".into(),
            last_name: "Ops".into(),
            email: Some("bob.bool@example.com".into()),
            current_title: Some("Java Engineer".into()),
            ..Default::default()
        })?;

        for q in ["java/AND", "foo.OR", "a,NOT,b", "foo/NEAR"] {
            let res = db.search_candidates_fts(q, 10);
            assert!(
                res.is_ok(),
                "search_candidates_fts({q:?}) failed with FTS5 syntax error: {:?}",
                res.err()
            );
        }

        let and_hits = db.search_candidates_fts("java AND rust", 10)?;
        assert_eq!(and_hits.len(), 1);
        assert_eq!(and_hits[0].first_name, "Alice");

        let or_hits = db.search_candidates_fts("rust OR ops", 10)?;
        assert_eq!(or_hits.len(), 2);

        let not_hits = db.search_candidates_fts("java NOT rust", 10)?;
        assert_eq!(not_hits.len(), 1);
        assert_eq!(not_hits[0].first_name, "Bob");

        Ok(())
    }

    #[test]
    fn test_empty_search_and_limit_usize_max() -> Result<()> {
        let db = Database::open_in_memory()?;
        for i in 0..3 {
            db.create_candidate_profile(&NewCandidateProfile {
                first_name: format!("User{i}"),
                last_name: "Test".into(),
                email: Some(format!("user{i}@example.com")),
                current_title: Some("Rust Engineer".into()),
                ..Default::default()
            })?;
        }

        // Empty query uses bounded SQL LIMIT/OFFSET
        let page0 = db.search_candidates_fts("", 2)?;
        assert_eq!(page0.len(), 2);
        let page_zero = db.search_candidates_fts("", 0)?;
        assert!(page_zero.is_empty());

        // limit = usize::MAX must clamp to i64::MAX instead of wrapping to -1
        let all_fts = db.search_candidates_fts("rust", usize::MAX)?;
        assert_eq!(all_fts.len(), 3);
        let all_empty = db.search_candidates_fts("", usize::MAX)?;
        assert_eq!(all_empty.len(), 3);
        let (paged_all, has_more) =
            db.query_talent_pool_paged("", None, None, None, usize::MAX, 0)?;
        assert_eq!(paged_all.len(), 3);
        assert!(!has_more);
        let (paged_fts, has_more_fts) =
            db.query_talent_pool_paged("rust", None, None, None, usize::MAX, 0)?;
        assert_eq!(paged_fts.len(), 3);
        assert!(!has_more_fts);

        // Offset pagination on empty query
        let (first, more1) = db.query_talent_pool_paged("", None, None, None, 2, 0)?;
        let (second, more2) = db.query_talent_pool_paged("", None, None, None, 2, 2)?;
        assert_eq!(first.len(), 2);
        assert!(more1);
        assert_eq!(second.len(), 1);
        assert!(!more2);

        Ok(())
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
        let hits = db.query_talent_pool(
            "(rust OR golang) AND kubernetes NOT intern",
            None,
            20,
            None,
            None,
        )?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].profile.first_name, "Alice");

        // Shorthand -term + AND NOT
        let hits2 = db.query_talent_pool("(rust OR golang) -intern", None, 20, None, None)?;
        assert_eq!(hits2.len(), 1);
        assert_eq!(hits2[0].profile.first_name, "Alice");

        // OR without NOT matches both Alice and Bob
        let hits3 = db.query_talent_pool("rust OR golang", None, 20, None, None)?;
        assert_eq!(hits3.len(), 2);

        // Quoted phrase
        let hits4 = db.query_talent_pool("\"Staff Python\"", None, 20, None, None)?;
        assert_eq!(hits4.len(), 1);
        assert_eq!(hits4[0].profile.first_name, "Carol");

        // Malformed query should not error
        let hits5 = db.query_talent_pool("(rust OR", None, 20, None, None)?;
        assert_eq!(hits5.len(), 1);

        // Literal NEAR must be escaped and not trigger FTS5 syntax errors
        assert_eq!(
            Database::build_fts_query("NEAR"),
            Some("\"near\"".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust NEAR python"),
            Some("rust* \"near\" python*".to_string())
        );
        let near_hits = db.search_candidates_fts("NEAR", 10)?;
        assert!(near_hits.is_empty());

        // Empty query fallback respects limit
        let limited = db.search_candidates_fts("", 2)?;
        assert_eq!(limited.len(), 2);

        Ok(())
    }

    #[test]
    fn test_query_talent_pool_tag_filter() -> Result<()> {
        let db = Database::open_in_memory()?;

        let alice = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Alice".into(),
            last_name: "Dev".into(),
            email: Some("alice.tag@example.com".into()),
            current_title: Some("Backend Engineer".into()),
            source: Some("direct".into()),
            tags: Some("Rust, SQLite".into()),
            ..Default::default()
        })?;
        let bob = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Bob".into(),
            last_name: "Dev".into(),
            email: Some("bob.tag@example.com".into()),
            current_title: Some("Backend Engineer".into()),
            source: Some("referral".into()),
            tags: Some("Rust, Go".into()),
            ..Default::default()
        })?;
        let carol = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Carol".into(),
            last_name: "Dev".into(),
            email: Some("carol.tag@example.com".into()),
            current_title: Some("Backend Engineer".into()),
            source: Some("direct".into()),
            tags: Some("Rust, Python".into()),
            ..Default::default()
        })?;
        let _archived = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Dana".into(),
            last_name: "Archived".into(),
            email: Some("dana.tag@example.com".into()),
            current_title: Some("Backend Engineer".into()),
            source: Some("direct".into()),
            tags: Some("Rust".into()),
            ..Default::default()
        })?;
        db.write_conn().execute(
            "UPDATE candidate_profiles SET status = 'archived' WHERE id = ?1",
            params![&_archived.id],
        )?;

        // Case-insensitive and whitespace-trimmed tag filter on unfiltered branch
        let (all_rust, more) = db.query_talent_pool_paged("", None, None, Some("  rUsT "), 2, 0)?;
        assert_eq!(all_rust.len(), 2);
        assert!(more);
        let (page2, more2) = db.query_talent_pool_paged("", None, None, Some("RUST"), 2, 2)?;
        assert_eq!(page2.len(), 1);
        assert!(!more2);

        // Blank tag filter is treated as None
        let (blank_tag, _) = db.query_talent_pool_paged("", None, None, Some("   "), 10, 0)?;
        assert_eq!(blank_tag.len(), 3);

        // Combined with source filter branch
        let (direct_rust, _) =
            db.query_talent_pool_paged("", Some("direct"), None, Some("sqlite"), 10, 0)?;
        assert_eq!(direct_rust.len(), 1);
        assert_eq!(direct_rust[0].profile.id, alice.id);

        // Combined with FTS query branch + source filter
        let (fts_rust, _) =
            db.query_talent_pool_paged("Backend", Some("referral"), None, Some("go"), 10, 0)?;
        assert_eq!(fts_rust.len(), 1);
        assert_eq!(fts_rust[0].profile.id, bob.id);

        // Combined with status filter
        let (archived_rust, _) =
            db.query_talent_pool_paged("", None, Some("archived"), Some("rust"), 10, 0)?;
        assert_eq!(archived_rust.len(), 1);
        assert_eq!(archived_rust[0].profile.id, _archived.id);

        // Soft-deleted candidate_tags row is excluded
        db.write_conn().execute(
            "UPDATE candidate_tags SET deleted_at = '2026-01-01T00:00:00Z'
             WHERE candidate_profile_id = ?1
               AND tag_id IN (SELECT id FROM tags WHERE name = 'Rust' COLLATE NOCASE)",
            params![&carol.id],
        )?;
        let after_ct_del = db.query_talent_pool("", None, 10, None, Some("rust"))?;
        let ids_ct: Vec<&str> = after_ct_del.iter().map(|e| e.profile.id.as_str()).collect();
        assert_eq!(ids_ct.len(), 2);
        assert!(!ids_ct.contains(&carol.id.as_str()));

        // Soft-deleted tag row is excluded
        db.write_conn().execute(
            "UPDATE tags SET deleted_at = '2026-01-01T00:00:00Z' WHERE name = 'SQLite' COLLATE NOCASE",
            [],
        )?;
        let after_tag_del = db.query_talent_pool("", None, 10, None, Some("sqlite"))?;
        assert!(after_tag_del.is_empty());

        Ok(())
    }
}
