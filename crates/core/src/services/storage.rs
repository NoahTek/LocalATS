use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::str::FromStr;

use anyhow::{Context, Result};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::Database;
use crate::services::job_attachments::mime_type_for_extension;

/// Managed file category tracked by LocalATS storage state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Resume,
    JobAttachment,
}

impl FileKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            FileKind::Resume => "resume",
            FileKind::JobAttachment => "job_attachment",
        }
    }

    pub fn table_name(&self) -> &'static str {
        match self {
            FileKind::Resume => "candidate_resumes",
            FileKind::JobAttachment => "job_attachments",
        }
    }
}

impl fmt::Display for FileKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FileKind {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "resume" | "resumes" => Ok(FileKind::Resume),
            "job_attachment" | "job_attachments" | "attachment" => Ok(FileKind::JobAttachment),
            other => anyhow::bail!("Unknown file kind: '{}'", other),
        }
    }
}

/// Effective storage location status derived from `has_local`, `has_remote`, and `pending_upload`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageLocation {
    Local,
    Server,
    Both,
    Pending,
}

impl StorageLocation {
    pub fn as_str(&self) -> &'static str {
        match self {
            StorageLocation::Local => "local",
            StorageLocation::Server => "server",
            StorageLocation::Both => "both",
            StorageLocation::Pending => "pending",
        }
    }

    pub fn resolve(has_local: bool, has_remote: bool, pending_upload: bool) -> Self {
        if pending_upload {
            StorageLocation::Pending
        } else if has_local && has_remote {
            StorageLocation::Both
        } else if has_remote && !has_local {
            StorageLocation::Server
        } else {
            StorageLocation::Local
        }
    }
}

impl fmt::Display for StorageLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StorageLocation {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "local" => Ok(StorageLocation::Local),
            "server" | "remote" => Ok(StorageLocation::Server),
            "both" => Ok(StorageLocation::Both),
            "pending" => Ok(StorageLocation::Pending),
            other => anyhow::bail!("Unknown storage location: '{}'", other),
        }
    }
}

/// Unified storage metadata row across `candidate_resumes` and `job_attachments`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageItem {
    pub id: String,
    pub kind: FileKind,
    pub file_name: String,
    pub file_size: i64,
    pub mime_type: Option<String>,
    pub sha256: Option<String>,
    pub has_local: bool,
    pub has_remote: bool,
    pub pending_upload: bool,
    pub remote_verified_at: Option<String>,
    pub location: StorageLocation,
    pub parent_id: String,
    pub parent_label: String,
    pub uploaded_at: String,
}

/// Aggregate disk usage and location counts across all active managed files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageSummary {
    pub local_bytes: i64,
    pub server_bytes: i64,
    pub local_only_count: usize,
    pub server_only_count: usize,
    pub both_count: usize,
    pub pending_count: usize,
    pub total_count: usize,
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Compute the lowercase hex SHA-256 digest of an in-memory byte slice.
pub fn compute_bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    bytes_to_hex(&hasher.finalize())
}

/// Compute the lowercase hex SHA-256 digest of a file on disk using streaming reads.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .with_context(|| format!("Failed to open file for SHA-256 hashing: {:?}", path))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("Failed to read file for SHA-256 hashing: {:?}", path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(bytes_to_hex(&hasher.finalize()))
}

fn normalize_sha256(sha256: &str) -> Result<String> {
    let normalized = sha256.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        anyhow::bail!("SHA-256 digest must not be empty");
    }
    Ok(normalized)
}

fn infer_mime_type(file_name: &str) -> Option<String> {
    Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| mime_type_for_extension(e).to_string())
}

impl Database {
    /// List active resumes and job attachments with unified storage metadata.
    ///
    /// Results are ordered newest-first by `uploaded_at DESC, id DESC`.
    pub fn list_storage_items(
        &self,
        kind_filter: Option<FileKind>,
        location_filter: Option<StorageLocation>,
    ) -> Result<Vec<StorageItem>> {
        let conn = self.read_conn();
        let mut items = Vec::new();

        if matches!(kind_filter, None | Some(FileKind::Resume)) {
            let mut stmt = conn.prepare(
                r#"
                SELECT
                    cr.id,
                    cr.file_name,
                    COALESCE(cr.file_size, 0),
                    cr.sha256,
                    cr.has_local,
                    cr.has_remote,
                    cr.pending_upload,
                    cr.remote_verified_at,
                    cr.candidate_profile_id,
                    TRIM(COALESCE(cp.first_name, '') || ' ' || COALESCE(cp.last_name, '')),
                    cr.uploaded_at
                FROM candidate_resumes cr
                LEFT JOIN candidate_profiles cp ON cr.candidate_profile_id = cp.id
                WHERE cr.deleted_at IS NULL
                ORDER BY cr.uploaded_at DESC, cr.id DESC
                "#,
            )?;
            let rows = stmt.query_map([], |row| {
                let id: String = row.get(0)?;
                let file_name: String = row.get(1)?;
                let file_size: i64 = row.get(2)?;
                let sha256: Option<String> = row.get(3)?;
                let has_local: bool = row.get::<_, i64>(4)? != 0;
                let has_remote: bool = row.get::<_, i64>(5)? != 0;
                let pending_upload: bool = row.get::<_, i64>(6)? != 0;
                let remote_verified_at: Option<String> = row.get(7)?;
                let parent_id: String = row.get(8)?;
                let raw_label: String = row.get(9)?;
                let uploaded_at: String = row.get(10)?;

                let parent_label = if raw_label.is_empty() {
                    parent_id.clone()
                } else {
                    raw_label
                };
                let location = StorageLocation::resolve(has_local, has_remote, pending_upload);
                let mime_type = infer_mime_type(&file_name);

                Ok(StorageItem {
                    id,
                    kind: FileKind::Resume,
                    file_name,
                    file_size: file_size.max(0),
                    mime_type,
                    sha256,
                    has_local,
                    has_remote,
                    pending_upload,
                    remote_verified_at,
                    location,
                    parent_id,
                    parent_label,
                    uploaded_at,
                })
            })?;
            for row in rows {
                let item = row?;
                if location_filter.map_or(true, |loc| item.location == loc) {
                    items.push(item);
                }
            }
        }

        if matches!(kind_filter, None | Some(FileKind::JobAttachment)) {
            let mut stmt = conn.prepare(
                r#"
                SELECT
                    ja.id,
                    ja.file_name,
                    COALESCE(ja.file_size, 0),
                    ja.mime_type,
                    ja.sha256,
                    ja.has_local,
                    ja.has_remote,
                    ja.pending_upload,
                    ja.remote_verified_at,
                    ja.job_id,
                    COALESCE(j.title, ''),
                    ja.uploaded_at
                FROM job_attachments ja
                LEFT JOIN jobs j ON ja.job_id = j.id
                WHERE ja.deleted_at IS NULL
                ORDER BY ja.uploaded_at DESC, ja.id DESC
                "#,
            )?;
            let rows = stmt.query_map([], |row| {
                let id: String = row.get(0)?;
                let file_name: String = row.get(1)?;
                let file_size: i64 = row.get(2)?;
                let mime_type: Option<String> = row.get(3)?;
                let sha256: Option<String> = row.get(4)?;
                let has_local: bool = row.get::<_, i64>(5)? != 0;
                let has_remote: bool = row.get::<_, i64>(6)? != 0;
                let pending_upload: bool = row.get::<_, i64>(7)? != 0;
                let remote_verified_at: Option<String> = row.get(8)?;
                let parent_id: String = row.get(9)?;
                let raw_label: String = row.get(10)?;
                let uploaded_at: String = row.get(11)?;

                let parent_label = if raw_label.is_empty() {
                    parent_id.clone()
                } else {
                    raw_label
                };
                let location = StorageLocation::resolve(has_local, has_remote, pending_upload);
                let resolved_mime_type = mime_type.or_else(|| infer_mime_type(&file_name));

                Ok(StorageItem {
                    id,
                    kind: FileKind::JobAttachment,
                    file_name,
                    file_size: file_size.max(0),
                    mime_type: resolved_mime_type,
                    sha256,
                    has_local,
                    has_remote,
                    pending_upload,
                    remote_verified_at,
                    location,
                    parent_id,
                    parent_label,
                    uploaded_at,
                })
            })?;
            for row in rows {
                let item = row?;
                if location_filter.map_or(true, |loc| item.location == loc) {
                    items.push(item);
                }
            }
        }

        items.sort_by(|a, b| {
            b.uploaded_at
                .cmp(&a.uploaded_at)
                .then_with(|| b.id.cmp(&a.id))
        });

        Ok(items)
    }

    /// Compute aggregate local/server byte usage and location counts for all active files.
    pub fn get_storage_summary(&self) -> Result<StorageSummary> {
        let items = self.list_storage_items(None, None)?;
        let mut summary = StorageSummary::default();

        for item in &items {
            if item.has_local {
                summary.local_bytes += item.file_size;
            }
            if item.has_remote {
                summary.server_bytes += item.file_size;
            }
            match item.location {
                StorageLocation::Local => summary.local_only_count += 1,
                StorageLocation::Server => summary.server_only_count += 1,
                StorageLocation::Both => summary.both_count += 1,
                StorageLocation::Pending => summary.pending_count += 1,
            }
            summary.total_count += 1;
        }

        Ok(summary)
    }

    /// Mark a file as uploaded and verified on the remote server.
    pub fn mark_file_uploaded(
        &self,
        kind: FileKind,
        id: &str,
        sha256: &str,
        verified_at: &str,
    ) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let verified = verified_at.trim();
        if verified.is_empty() {
            anyhow::bail!("remote verification timestamp must not be empty");
        }
        let sql = format!(
            "UPDATE {} SET sha256 = ?1, has_remote = 1, pending_upload = 0, remote_verified_at = ?2, updated_at = CURRENT_TIMESTAMP WHERE id = ?3 AND deleted_at IS NULL",
            kind.table_name()
        );
        let conn = self.write_conn();
        let affected = conn.execute(&sql, params![sha, verified, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        Ok(())
    }

    /// Mark a file as queued for upload to the remote server.
    pub fn mark_file_pending_upload(&self, kind: FileKind, id: &str, sha256: &str) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let sql = format!(
            "UPDATE {} SET sha256 = ?1, pending_upload = 1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2 AND deleted_at IS NULL",
            kind.table_name()
        );
        let conn = self.write_conn();
        let affected = conn.execute(&sql, params![sha, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        Ok(())
    }

    /// Mark a file's local copy as removed.
    ///
    /// Enforces the last-copy safety guard: refuses unless a verified remote copy exists
    /// (`has_remote == 1`, non-empty `sha256`, and non-empty `remote_verified_at`).
    pub fn mark_file_local_removed(&self, kind: FileKind, id: &str) -> Result<()> {
        let table = kind.table_name();
        let select_sql = format!(
            "SELECT has_remote, sha256, remote_verified_at FROM {} WHERE id = ?1 AND deleted_at IS NULL",
            table
        );
        let update_sql = format!(
            "UPDATE {} SET has_local = 0, pending_upload = 0, updated_at = CURRENT_TIMESTAMP WHERE id = ?1 AND deleted_at IS NULL",
            table
        );

        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let (has_remote, sha256, remote_verified_at): (i64, Option<String>, Option<String>) = tx
            .query_row(&select_sql, params![id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(|_| anyhow::anyhow!("{} '{}' not found", kind, id))?;

        if has_remote == 0 {
            anyhow::bail!(
                "Cannot remove local copy of {} '{}': no remote copy exists",
                kind,
                id
            );
        }
        let has_valid_sha = sha256.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
        let is_verified = remote_verified_at
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !has_valid_sha || !is_verified {
            anyhow::bail!(
                "Cannot remove local copy of {} '{}': remote copy SHA-256 checksum is not verified",
                kind,
                id
            );
        }

        tx.execute(&update_sql, params![id])?;
        tx.commit()?;
        Ok(())
    }

    /// Mark a file's remote copy as removed.
    ///
    /// Enforces the last-copy safety guard: refuses if `has_local == 0`.
    pub fn mark_file_remote_removed(&self, kind: FileKind, id: &str) -> Result<()> {
        let table = kind.table_name();
        let select_sql = format!(
            "SELECT has_local FROM {} WHERE id = ?1 AND deleted_at IS NULL",
            table
        );
        let update_sql = format!(
            "UPDATE {} SET has_remote = 0, remote_verified_at = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ?1 AND deleted_at IS NULL",
            table
        );

        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let has_local: i64 = tx
            .query_row(&select_sql, params![id], |row| row.get(0))
            .map_err(|_| anyhow::anyhow!("{} '{}' not found", kind, id))?;

        if has_local == 0 {
            anyhow::bail!(
                "Cannot remove remote copy of {} '{}': no local copy exists",
                kind,
                id
            );
        }

        tx.execute(&update_sql, params![id])?;
        tx.commit()?;
        Ok(())
    }

    /// Record that a local copy of the file is present on disk with the given path, size, and hash.
    pub fn mark_file_local_present(
        &self,
        kind: FileKind,
        id: &str,
        file_path: &str,
        file_size: i64,
        sha256: &str,
    ) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let sql = format!(
            "UPDATE {} SET file_path = ?1, file_size = ?2, sha256 = ?3, has_local = 1, updated_at = CURRENT_TIMESTAMP WHERE id = ?4 AND deleted_at IS NULL",
            kind.table_name()
        );
        let conn = self.write_conn();
        let affected = conn.execute(&sql, params![file_path, file_size.max(0), sha, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{NewCandidateProfile, NewClient, NewJob};
    use std::fs;

    fn seed_fixture(db: &Database) -> (String, String, String, String) {
        let client = db
            .create_client(&NewClient {
                name: "Acme Corp".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                notes: None,
                fee_percentage: None,
            })
            .unwrap();
        let job = db
            .create_job(&NewJob {
                client_id: client.id.clone(),
                title: "Rust Engineer".to_string(),
                department: None,
                location: None,
                employment_type: None,
                salary_min: None,
                salary_max: None,
                currency: None,
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: None,
                description: None,
                pipeline_stages: None,
                save_as_client_default: None,
            })
            .unwrap();
        let candidate = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Ada".to_string(),
                last_name: "Lovelace".to_string(),
                email: Some("ada@example.com".to_string()),
                phone: None,
                linkedin_url: None,
                current_company: None,
                current_title: None,
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: None,
                tags: None,
                notes: None,
            })
            .unwrap();
        let resume = db
            .add_resume(
                &candidate.id,
                "ada_cv.pdf",
                "/tmp/ada_cv.pdf",
                Some(1024),
                Some("rust"),
            )
            .unwrap();
        let attachment = db
            .add_job_attachment(
                &job.id,
                "jd.docx",
                "/tmp/jd.docx",
                Some(2048),
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            )
            .unwrap();
        (candidate.id, job.id, resume.id, attachment.id)
    }

    #[test]
    fn compute_sha256_matches_known_vectors() {
        assert_eq!(
            compute_bytes_sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            compute_bytes_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.bin");
        let payload = vec![0x42u8; 200_000];
        fs::write(&file, &payload).unwrap();
        assert_eq!(
            compute_file_sha256(&file).unwrap(),
            compute_bytes_sha256(&payload)
        );
    }

    #[test]
    fn list_and_summary_cover_all_locations() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, attachment_id) = seed_fixture(&db);

        // Initially both are local-only.
        let items = db.list_storage_items(None, None).unwrap();
        assert_eq!(items.len(), 2);
        let summary = db.get_storage_summary().unwrap();
        assert_eq!(
            summary,
            StorageSummary {
                local_bytes: 3072,
                server_bytes: 0,
                local_only_count: 2,
                server_only_count: 0,
                both_count: 0,
                pending_count: 0,
                total_count: 2,
            }
        );

        let resume_item = items.iter().find(|i| i.id == resume_id).unwrap();
        assert_eq!(resume_item.kind, FileKind::Resume);
        assert_eq!(resume_item.parent_label, "Ada Lovelace");
        assert_eq!(resume_item.mime_type.as_deref(), Some("application/pdf"));

        let att_item = items.iter().find(|i| i.id == attachment_id).unwrap();
        assert_eq!(att_item.kind, FileKind::JobAttachment);
        assert_eq!(att_item.parent_label, "Rust Engineer");

        // Mark resume pending upload, attachment uploaded (Both).
        let hash_a = compute_bytes_sha256(b"resume");
        let hash_b = compute_bytes_sha256(b"jd");
        db.mark_file_pending_upload(FileKind::Resume, &resume_id, &hash_a)
            .unwrap();
        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &attachment_id,
            &hash_b,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();

        let pending_only = db
            .list_storage_items(None, Some(StorageLocation::Pending))
            .unwrap();
        assert_eq!(pending_only.len(), 1);
        assert_eq!(pending_only[0].id, resume_id);

        let both_only = db
            .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Both))
            .unwrap();
        assert_eq!(both_only.len(), 1);
        assert_eq!(both_only[0].id, attachment_id);

        let summary = db.get_storage_summary().unwrap();
        assert_eq!(summary.local_bytes, 3072);
        assert_eq!(summary.server_bytes, 2048);
        assert_eq!(summary.pending_count, 1);
        assert_eq!(summary.both_count, 1);
        assert_eq!(summary.local_only_count, 0);
        assert_eq!(summary.server_only_count, 0);
        assert_eq!(summary.total_count, 2);

        // Remove local copy of verified attachment -> Server-only.
        db.mark_file_local_removed(FileKind::JobAttachment, &attachment_id)
            .unwrap();
        let summary = db.get_storage_summary().unwrap();
        assert_eq!(summary.local_bytes, 1024);
        assert_eq!(summary.server_bytes, 2048);
        assert_eq!(summary.server_only_count, 1);
        assert_eq!(summary.both_count, 0);

        // Re-materialize local copy -> Both again.
        db.mark_file_local_present(
            FileKind::JobAttachment,
            &attachment_id,
            "/tmp/restored_jd.docx",
            2048,
            &hash_b,
        )
        .unwrap();
        let restored = db
            .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Both))
            .unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].has_local, true);
        assert_eq!(restored[0].has_remote, true);
    }

    #[test]
    fn last_copy_guards_prevent_data_loss() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, attachment_id) = seed_fixture(&db);

        // Cannot remove local copy when no remote copy exists.
        let err = db
            .mark_file_local_removed(FileKind::Resume, &resume_id)
            .unwrap_err();
        assert!(err.to_string().contains("no remote copy"), "{err}");

        // Cannot remove local copy when has_remote=1 but sha256 / remote_verified_at missing.
        {
            let conn = db.write_conn();
            conn.execute(
                "UPDATE candidate_resumes SET has_remote = 1, sha256 = NULL, remote_verified_at = NULL WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();
        }
        let err = db
            .mark_file_local_removed(FileKind::Resume, &resume_id)
            .unwrap_err();
        assert!(err.to_string().contains("not verified"), "{err}");

        // Verify attachment remotely, remove local copy, then removing remote copy must fail.
        let hash = compute_bytes_sha256(b"jd");
        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &attachment_id,
            &hash,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();
        db.mark_file_local_removed(FileKind::JobAttachment, &attachment_id)
            .unwrap();
        let err = db
            .mark_file_remote_removed(FileKind::JobAttachment, &attachment_id)
            .unwrap_err();
        assert!(err.to_string().contains("no local copy"), "{err}");

        // Restore local copy, then removing remote copy succeeds.
        db.mark_file_local_present(
            FileKind::JobAttachment,
            &attachment_id,
            "/tmp/jd.docx",
            2048,
            &hash,
        )
        .unwrap();
        db.mark_file_remote_removed(FileKind::JobAttachment, &attachment_id)
            .unwrap();
        let item = db
            .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Local))
            .unwrap();
        assert_eq!(item.len(), 1);
        assert!(!item[0].has_remote);
        assert!(item[0].remote_verified_at.is_none());
    }
}
