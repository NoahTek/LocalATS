use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use uuid::Uuid;

/// Maximum bytes copied from a source path during resume commit/ingest.
const MAX_RESUME_COPY_BYTES: u64 = 25 * 1024 * 1024;
/// Maximum UTF-8 bytes accepted for `CommitResumeItem.raw_text`.
const MAX_RAW_TEXT_BYTES: usize = 5 * 1024 * 1024;

fn validate_regular_non_symlink(src: &Path, max_bytes: u64) -> Result<()> {
    let lmeta = fs::symlink_metadata(src)?;
    if lmeta.file_type().is_symlink() {
        anyhow::bail!("refusing to read symlink");
    }
    if !lmeta.is_file() {
        anyhow::bail!("not a regular file");
    }
    if lmeta.len() > max_bytes {
        anyhow::bail!("exceeds {} MB limit", max_bytes / (1024 * 1024));
    }
    Ok(())
}

fn copy_file_bounded(src: &Path, dest: &Path, max_bytes: u64) -> Result<()> {
    validate_regular_non_symlink(src, max_bytes)?;
    let mut file = fs::File::open(src)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        anyhow::bail!("not a regular file");
    }
    if meta.len() > max_bytes {
        anyhow::bail!("exceeds {} MB limit", max_bytes / (1024 * 1024));
    }
    let parent = dest
        .parent()
        .ok_or_else(|| anyhow::anyhow!("destination path has no parent directory: {:?}", dest))?;
    let tmp_path = parent.join(format!(".commit-{}.tmp", Uuid::new_v4()));
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;
    let copy_res = std::io::copy(
        &mut file.by_ref().take(max_bytes.saturating_add(1)),
        &mut out,
    );
    drop(out);
    match copy_res {
        Ok(copied) if copied <= max_bytes => {
            if let Err(err) = fs::rename(&tmp_path, dest) {
                let _ = fs::remove_file(&tmp_path);
                return Err(err.into());
            }
            Ok(())
        }
        Ok(_) => {
            let _ = fs::remove_file(&tmp_path);
            anyhow::bail!("exceeds {} MB limit", max_bytes / (1024 * 1024));
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err.into())
        }
    }
}

use crate::db::Database;
use crate::get_app_data_dir;
use crate::models::{CandidateProfile, CandidateResume, NewCandidateProfile, NewJobApplication};
use crate::services::files;

use super::super::{
    extract_text_from_file_with_ocr, has_usable_resume_text, parse_candidate_metadata_with_aliases,
    resolve_ocr_engine, CommitIngestResult, CommitResumeItem, IngestedCandidateRecord,
    ParsedResume,
};
use super::staging::{
    cleanup_staged_file_if_managed, get_resume_staging_dir, is_in_staging_dir,
    is_supported_resume_ext,
};
use super::{
    build_merged_profile_update, non_empty_json, sanitize_resume_filename, CandidateProfilePatch,
};

fn is_unique_constraint_error(err: &anyhow::Error) -> bool {
    if let Some(rusqlite::Error::SqliteFailure(sqlite_err, _)) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<rusqlite::Error>())
    {
        return matches!(
            sqlite_err.extended_code.get(),
            rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE | rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
        );
    }
    false
}

struct AttachResumeInput<'a> {
    safe_file_name: &'a str,
    target_path_str: &'a str,
    file_size: Option<i64>,
    raw_text: &'a str,
    job_id: Option<&'a str>,
}

fn update_existing_and_attach_resume(
    db: &Database,
    existing: &CandidateProfile,
    item: &CommitResumeItem,
    email: &str,
    source_str: &str,
    clean_tags: Option<String>,
    attach: AttachResumeInput<'_>,
) -> Result<(CandidateProfile, CandidateResume, bool, Option<String>)> {
    let update = build_merged_profile_update(
        existing,
        CandidateProfilePatch {
            first_name: item.first_name.clone(),
            last_name: item.last_name.clone(),
            email: Some(email.to_string()),
            phone: item.phone.clone(),
            linkedin_url: item.linkedin_url.clone(),
            current_company: item.current_company.clone(),
            current_title: item.current_title.clone(),
            location: item.location.clone(),
            highest_education: item.highest_education.clone(),
            educations: &item.educations,
            total_experience_years: item.total_experience_years,
            experiences: &item.experiences,
            additional_links: &item.additional_links,
            certifications: &item.certifications,
            languages: &item.languages,
            source: source_str.to_string(),
            tags: clean_tags,
        },
    );

    let (profile, resume) = {
        let mut conn = db.try_write_conn()?;
        let tx = conn.transaction()?;
        let profile = Database::update_candidate_profile_conn(&tx, &existing.id, &update)?;
        let mut resume = Database::add_resume_conn(
            &tx,
            &profile.id,
            attach.safe_file_name,
            attach.target_path_str,
            attach.file_size,
            Some(attach.raw_text),
        )?;
        if let Some(ref method) = item.parse_method {
            Database::update_resume_parse_method_conn(&tx, &resume.id, method).with_context(
                || format!("Failed to update resume parse method for {}", resume.id),
            )?;
            resume.parse_method = method.clone();
        }
        tx.commit()?;
        (profile, resume)
    };

    let mut did_submit = false;
    let mut submit_error = None;
    if let Some(jid) = attach.job_id {
        match db.submit_candidate_to_job(&NewJobApplication {
            job_id: jid.to_string(),
            candidate_profile_id: profile.id.clone(),
            current_stage_id: None,
            stage_position: Some(0),
            rating: Some(4),
            status: Some("active".to_string()),
        }) {
            Ok(_) => did_submit = true,
            Err(err) if is_unique_constraint_error(&err) => {}
            Err(err) => {
                submit_error = Some(format!(
                    "{}: failed to submit to job {} ({})",
                    item.file_name, jid, err
                ));
            }
        }
    }

    Ok((profile, resume, did_submit, submit_error))
}

/// Directory where resumes are stored locally on the user's filesystem
pub fn get_resume_storage_dir() -> Result<PathBuf> {
    let mut dir = get_app_data_dir();
    dir.push("resumes");
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create resume storage directory at {:?}", dir))?;
    Ok(dir)
}

/// Return `true` if `path` canonicalizes to a location inside the managed resume storage directory.
pub fn is_in_resume_storage_dir(path: &Path) -> bool {
    let Ok(storage_dir) = get_resume_storage_dir() else {
        return false;
    };
    files::is_in_dir(path, &storage_dir)
}

/// Commit reviewed resume items into SQLite, copying files into managed storage and optionally submitting to a job.
pub fn commit_reviewed_resumes(
    db: &Database,
    items: &[CommitResumeItem],
    source_override: Option<&str>,
    job_id: Option<&str>,
) -> CommitIngestResult {
    commit_reviewed_resumes_checked(db, items, source_override, job_id, false)
}

/// Commit reviewed resume items, optionally requiring that every `staged_path` resides in the managed staging directory.
pub fn commit_reviewed_resumes_checked(
    db: &Database,
    items: &[CommitResumeItem],
    source_override: Option<&str>,
    job_id: Option<&str>,
    require_staged_dir: bool,
) -> CommitIngestResult {
    let mut created = 0usize;
    let mut updated = 0usize;
    let mut skipped = 0usize;
    let mut submitted = 0usize;
    let mut ingested = Vec::new();
    let mut errors = Vec::new();

    let canonical_staging = get_resume_staging_dir()
        .ok()
        .and_then(|d| d.canonicalize().ok());

    let source_str = source_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("bulk_sourcing")
        .to_string();

    for item in items {
        let src_path = Path::new(&item.staged_path);
        if require_staged_dir && !is_in_staging_dir(src_path) {
            errors.push(format!(
                "{}: invalid or expired staged file reference",
                item.file_name
            ));
            continue;
        }

        let normalized_email = item
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(|e| e.to_lowercase());

        let clean_tags = item
            .tags
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);

        let safe_file_name = sanitize_resume_filename(&item.file_name, "resume");

        // Check duplicate/skip BEFORE copying the resume file into managed storage.
        let existing_profile = if let Some(ref email) = normalized_email {
            match db.get_candidate_by_email(email) {
                Ok(opt) => opt,
                Err(err) => {
                    errors.push(format!("{}: {}", item.file_name, err));
                    continue;
                }
            }
        } else {
            None
        };

        if existing_profile.is_some() && !item.update_if_duplicate {
            if let Some(ref staging) = canonical_staging {
                cleanup_staged_file_if_managed(src_path, staging);
            }
            skipped += 1;
            continue;
        }

        if let Some(ref cached) = item.raw_text {
            if cached.len() > MAX_RAW_TEXT_BYTES {
                errors.push(format!(
                    "{}: raw_text exceeds {} MB limit",
                    item.file_name,
                    MAX_RAW_TEXT_BYTES / (1024 * 1024)
                ));
                continue;
            }
        }

        let raw_text = match item
            .raw_text
            .as_ref()
            .filter(|t| !t.trim().is_empty())
            .cloned()
        {
            Some(cached) => cached,
            None => match extract_text_from_file_with_ocr(src_path, resolve_ocr_engine(db)) {
                Ok(t) => t,
                Err(err) => {
                    errors.push(format!("{}: {}", item.file_name, err));
                    continue;
                }
            },
        };

        let storage_dir = match get_resume_storage_dir() {
            Ok(d) => d,
            Err(err) => {
                errors.push(format!("{}: {}", item.file_name, err));
                continue;
            }
        };

        let unique_filename = format!("{}_{}", Uuid::new_v4(), safe_file_name);
        let target_path = storage_dir.join(&unique_filename);
        let copy_res = copy_file_bounded(src_path, &target_path, MAX_RESUME_COPY_BYTES);
        if let Err(err) = copy_res {
            errors.push(format!(
                "{}: failed to store file ({})",
                item.file_name, err
            ));
            continue;
        }
        let file_size = fs::metadata(&target_path).map(|m| m.len() as i64).ok();

        let target_path_str = match target_path.to_str() {
            Some(s) => s,
            None => {
                let _ = fs::remove_file(&target_path);
                errors.push(format!(
                    "{}: stored file path is not valid UTF-8",
                    item.file_name
                ));
                continue;
            }
        };

        if let Some(ref existing) = existing_profile {
            let email = normalized_email.as_deref().unwrap_or_default();
            match update_existing_and_attach_resume(
                db,
                existing,
                item,
                email,
                &source_str,
                clean_tags.clone(),
                AttachResumeInput {
                    safe_file_name: &safe_file_name,
                    target_path_str,
                    file_size,
                    raw_text: &raw_text,
                    job_id,
                },
            ) {
                Ok((profile, resume, did_submit, submit_err)) => {
                    updated += 1;
                    if did_submit {
                        submitted += 1;
                    }
                    if let Some(err_msg) = submit_err {
                        errors.push(err_msg);
                    }
                    if let Some(ref staging) = canonical_staging {
                        cleanup_staged_file_if_managed(src_path, staging);
                    }
                    ingested.push(IngestedCandidateRecord { profile, resume });
                }
                Err(err) => {
                    let _ = fs::remove_file(&target_path);
                    errors.push(format!("{}: {}", item.file_name, err));
                }
            }
            continue;
        }

        let highest_education = item
            .highest_education
            .clone()
            .or_else(|| item.educations.first().map(|e| e.canonical.clone()));
        let new_profile = NewCandidateProfile {
            first_name: if item.first_name.trim().is_empty() {
                "Candidate".to_string()
            } else {
                item.first_name.trim().to_string()
            },
            last_name: item.last_name.trim().to_string(),
            email: normalized_email.clone(),
            phone: item.phone.clone(),
            linkedin_url: item.linkedin_url.clone(),
            current_company: item.current_company.clone(),
            current_title: item.current_title.clone(),
            location: item.location.clone(),
            highest_education,
            educations_json: non_empty_json(&item.educations),
            total_experience_years: item.total_experience_years,
            experiences_json: non_empty_json(&item.experiences),
            additional_links_json: non_empty_json(&item.additional_links),
            certifications_json: non_empty_json(&item.certifications),
            languages_json: non_empty_json(&item.languages),
            source: Some(source_str.clone()),
            tags: clean_tags.clone(),
            notes: Some(format!(
                "Ingested from {} ({} chars).",
                safe_file_name,
                raw_text.len()
            )),
        };

        match db.create_candidate_with_resume_tx(
            &new_profile,
            &safe_file_name,
            target_path_str,
            file_size,
            Some(&raw_text),
            item.parse_method.as_deref(),
            job_id,
        ) {
            Ok((profile, resume, did_submit)) => {
                created += 1;
                if did_submit {
                    submitted += 1;
                }
                if let Some(ref staging) = canonical_staging {
                    cleanup_staged_file_if_managed(src_path, staging);
                }
                ingested.push(IngestedCandidateRecord { profile, resume });
            }
            Err(err) if is_unique_constraint_error(&err) => {
                if let Some(ref email) = normalized_email {
                    match db.get_candidate_by_email(email) {
                        Ok(Some(existing)) => {
                            if !item.update_if_duplicate {
                                let _ = fs::remove_file(&target_path);
                                if let Some(ref staging) = canonical_staging {
                                    cleanup_staged_file_if_managed(src_path, staging);
                                }
                                skipped += 1;
                                continue;
                            }
                            match update_existing_and_attach_resume(
                                db,
                                &existing,
                                item,
                                email,
                                &source_str,
                                clean_tags.clone(),
                                AttachResumeInput {
                                    safe_file_name: &safe_file_name,
                                    target_path_str,
                                    file_size,
                                    raw_text: &raw_text,
                                    job_id,
                                },
                            ) {
                                Ok((profile, resume, did_submit, submit_err)) => {
                                    updated += 1;
                                    if did_submit {
                                        submitted += 1;
                                    }
                                    if let Some(err_msg) = submit_err {
                                        errors.push(err_msg);
                                    }
                                    if let Some(ref staging) = canonical_staging {
                                        cleanup_staged_file_if_managed(src_path, staging);
                                    }
                                    ingested.push(IngestedCandidateRecord { profile, resume });
                                }
                                Err(update_err) => {
                                    let _ = fs::remove_file(&target_path);
                                    errors.push(format!("{}: {}", item.file_name, update_err));
                                }
                            }
                        }
                        Ok(None) => {
                            let _ = fs::remove_file(&target_path);
                            errors.push(format!("{}: {}", item.file_name, err));
                        }
                        Err(lookup_err) => {
                            let _ = fs::remove_file(&target_path);
                            errors.push(format!("{}: {}", item.file_name, lookup_err));
                        }
                    }
                } else {
                    let _ = fs::remove_file(&target_path);
                    errors.push(format!("{}: {}", item.file_name, err));
                }
            }
            Err(err) => {
                let _ = fs::remove_file(&target_path);
                errors.push(format!("{}: {}", item.file_name, err));
            }
        }
    }

    CommitIngestResult {
        created,
        updated,
        skipped,
        submitted,
        ingested,
        errors,
    }
}

/// Ingest a resume file (PDF, DOCX, or DOC): extracts text, parses metadata, copies file to
/// persistent storage, creates or finds candidate profile, and inserts candidate resume record.
pub fn ingest_resume_file(
    db: &Database,
    file_path: &Path,
) -> Result<(CandidateProfile, CandidateResume)> {
    validate_regular_non_symlink(file_path, MAX_RESUME_COPY_BYTES)?;
    let original_name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("resume.pdf");
    let safe_name = sanitize_resume_filename(original_name, "resume.pdf");

    let storage_dir = get_resume_storage_dir()?;
    let raw_docx_name = super::super::extract::normalized_docx_display_name(&safe_name);
    let docx_name = sanitize_resume_filename(&raw_docx_name, "resume.docx");
    let docx_id = Uuid::new_v4();
    let docx_target = storage_dir.join(format!("{}_{}", docx_id, docx_name));
    let docx_staged = storage_dir.join(format!(".{}_{}.tmp", docx_id, docx_name));

    let (raw_text, parsed, stored_name, target_path, staged_path, file_size) =
        if super::super::extract::normalize_doc_to_docx_path(file_path, &docx_staged) {
            // 1. Extract text directly from staged normalized DOCX
            let raw_text = match super::super::extract::extract_text_from_docx(&docx_staged) {
                Ok(t) => t,
                Err(err) => {
                    let _ = fs::remove_file(&docx_staged);
                    return Err(err);
                }
            };
            if !has_usable_resume_text(&raw_text) {
                let _ = fs::remove_file(&docx_staged);
                anyhow::bail!("No readable text extracted (possibly a scanned or image-only PDF)");
            }

            // 2. Parse candidate metadata with normalized DOCX name
            let aliases = db.list_skill_aliases().unwrap_or_default();
            let parsed = parse_candidate_metadata_with_aliases(&raw_text, &docx_name, &aliases);
            let file_size = fs::metadata(&docx_staged).map(|m| m.len() as i64).ok();
            (
                raw_text,
                parsed,
                docx_name,
                docx_target,
                Some(docx_staged),
                file_size,
            )
        } else {
            // 1. Extract text from PDF / DOCX / DOC
            let raw_text = extract_text_from_file_with_ocr(file_path, resolve_ocr_engine(db))?;
            if !has_usable_resume_text(&raw_text) {
                anyhow::bail!("No readable text extracted (possibly a scanned or image-only PDF)");
            }

            // 2. Parse candidate metadata
            let aliases = db.list_skill_aliases().unwrap_or_default();
            let parsed = parse_candidate_metadata_with_aliases(&raw_text, original_name, &aliases);

            // 3. Save bounded atomic copy to persistent resume directory
            let unique_filename = format!("{}_{}", Uuid::new_v4(), safe_name);
            let target_path = storage_dir.join(&unique_filename);
            copy_file_bounded(file_path, &target_path, MAX_RESUME_COPY_BYTES)
                .with_context(|| format!("Failed to copy resume to {:?}", target_path))?;
            let file_size = fs::metadata(&target_path).map(|m| m.len() as i64).ok();

            (raw_text, parsed, safe_name, target_path, None, file_size)
        };

    let mut renamed = staged_path.is_none();
    let res: Result<(CandidateProfile, CandidateResume)> = (|| {
        // 4. Create or find Candidate Profile
        let profile = if let Some(ref email) = parsed.email {
            if let Some(existing) = db.get_candidate_by_email(email)? {
                existing
            } else {
                match create_profile_from_parsed(db, &parsed) {
                    Ok(created) => created,
                    Err(err) if is_unique_constraint_error(&err) => {
                        if let Some(existing) = db.get_candidate_by_email(email)? {
                            existing
                        } else {
                            return Err(err);
                        }
                    }
                    Err(err) => return Err(err),
                }
            }
        } else {
            create_profile_from_parsed(db, &parsed)?
        };

        // 5. Promote staged dotfile to final target path (if any) and insert Candidate Resume Record
        let target_path_str = target_path.to_str().ok_or_else(|| {
            anyhow::anyhow!("Stored resume path is not valid UTF-8: {:?}", target_path)
        })?;
        if let Some(ref staged) = staged_path {
            fs::rename(staged, &target_path)
                .with_context(|| format!("Failed to finalize resume at {:?}", target_path))?;
            renamed = true;
        }
        let resume = db.add_resume(
            &profile.id,
            &stored_name,
            target_path_str,
            file_size,
            Some(&raw_text),
        )?;

        Ok((profile, resume))
    })();

    if res.is_err() {
        if let Some(ref staged) = staged_path {
            if renamed {
                let _ = fs::remove_file(&target_path);
            } else {
                let _ = fs::remove_file(staged);
            }
        } else {
            let _ = fs::remove_file(&target_path);
        }
    }

    res
}

fn create_profile_from_parsed(db: &Database, parsed: &ParsedResume) -> Result<CandidateProfile> {
    let tags_str = if parsed.tags.is_empty() {
        None
    } else {
        Some(parsed.tags.join(", "))
    };

    let highest_education = parsed.educations.first().map(|e| e.canonical.clone());

    let new_profile = NewCandidateProfile {
        first_name: parsed.first_name.clone(),
        last_name: parsed.last_name.clone(),
        email: parsed.email.clone(),
        phone: parsed.phone.clone(),
        linkedin_url: parsed.linkedin_url.clone(),
        current_company: parsed.current_company.clone(),
        current_title: parsed.current_title.clone(),
        location: parsed.location.clone(),
        highest_education,
        educations_json: non_empty_json(&parsed.educations),
        total_experience_years: parsed.total_experience_years,
        experiences_json: non_empty_json(&parsed.experiences),
        additional_links_json: non_empty_json(&parsed.additional_links),
        certifications_json: non_empty_json(&parsed.certifications),
        languages_json: non_empty_json(&parsed.languages),
        source: Some("resume_ingestion".to_string()),
        tags: tags_str,
        notes: Some(format!(
            "Auto-ingested from resume ({} characters extracted).",
            parsed.raw_text.len()
        )),
    };

    db.create_candidate_profile(&new_profile)
}

/// Launch the external system PDF viewer (Chrome, Edge, Preview, Evince, etc.)
pub fn open_resume_in_external_viewer(resume_path: &Path) -> Result<()> {
    if !resume_path.exists() {
        anyhow::bail!("Resume file does not exist at {:?}", resume_path);
    }
    let storage_dir = get_resume_storage_dir()?;
    let canonical_storage = storage_dir.canonicalize().with_context(|| {
        format!(
            "Failed to resolve resume storage directory {:?}",
            storage_dir
        )
    })?;
    let canonical_path = resume_path
        .canonicalize()
        .with_context(|| format!("Failed to resolve resume path {:?}", resume_path))?;
    if !canonical_path.starts_with(&canonical_storage) {
        anyhow::bail!("Refusing to open file outside managed resume storage directory");
    }
    if !canonical_path.is_file() || !is_supported_resume_ext(&canonical_path) {
        anyhow::bail!("Refusing to open unsupported resume file type");
    }
    open::that(&canonical_path)
        .with_context(|| format!("Failed to launch external viewer for {:?}", canonical_path))?;
    Ok(())
}

/// Delete resume files that live inside LocalATS's managed resume storage directory.
pub fn delete_stored_resume_files(paths: &[String]) {
    let Ok(storage_dir) = get_resume_storage_dir() else {
        return;
    };
    crate::services::files::delete_stored_files_in_dir(&storage_dir, paths);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_unique_constraint_error_matches_only_unique_and_primary_key() {
        let unique_err = anyhow::Error::new(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ConstraintViolation,
                extended_code: std::num::NonZero::new(rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
                    .expect("non-zero"),
            },
            None,
        ));
        let pk_err = anyhow::Error::new(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ConstraintViolation,
                extended_code: std::num::NonZero::new(rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY)
                    .expect("non-zero"),
            },
            None,
        ));
        let check_err = anyhow::Error::new(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ConstraintViolation,
                extended_code: std::num::NonZero::new(rusqlite::ffi::SQLITE_CONSTRAINT_CHECK)
                    .expect("non-zero"),
            },
            None,
        ));
        let text_err = anyhow::anyhow!("UNIQUE constraint failed: fake");

        assert!(is_unique_constraint_error(&unique_err));
        assert!(is_unique_constraint_error(&pk_err));
        assert!(!is_unique_constraint_error(&check_err));
        assert!(!is_unique_constraint_error(&text_err));
    }

    #[test]
    fn open_resume_in_external_viewer_rejects_outside_and_bad_ext() {
        let outside = std::env::temp_dir().join(format!("localats_ext_{}.pdf", Uuid::new_v4()));
        fs::write(&outside, b"%PDF-1.4").unwrap();
        let err = open_resume_in_external_viewer(&outside).unwrap_err();
        let _ = fs::remove_file(&outside);
        assert!(err.to_string().contains("outside managed resume storage"));

        let storage = get_resume_storage_dir().unwrap();
        let bad_ext = storage.join(format!("localats_bad_{}.sh", Uuid::new_v4()));
        fs::write(&bad_ext, b"#!/bin/sh\n").unwrap();
        let err = open_resume_in_external_viewer(&bad_ext).unwrap_err();
        let _ = fs::remove_file(&bad_ext);
        assert!(err.to_string().contains("unsupported resume file type"));
    }

    #[cfg(unix)]
    #[test]
    fn delete_stored_resume_files_unlinks_symlink_without_deleting_target() {
        let storage = tempfile::tempdir().unwrap();
        let active = storage.path().join("active.pdf");
        let link = storage.path().join("alias.pdf");
        fs::write(&active, b"active content").unwrap();
        std::os::unix::fs::symlink(&active, &link).unwrap();

        let outside_dir = tempfile::tempdir().unwrap();
        let outside_target = outside_dir.path().join("outside.pdf");
        let outside_link = storage.path().join("outside_alias.pdf");
        fs::write(&outside_target, b"outside content").unwrap();
        std::os::unix::fs::symlink(&outside_target, &outside_link).unwrap();

        let dir_link = storage.path().join("dir_alias");
        std::os::unix::fs::symlink(outside_dir.path(), &dir_link).unwrap();
        let through_dir_link = dir_link.join("outside.pdf");

        let regular = storage.path().join("regular.pdf");
        fs::write(&regular, b"regular content").unwrap();

        crate::services::files::delete_stored_files_in_dir(
            storage.path(),
            &[
                link.to_string_lossy().into_owned(),
                outside_link.to_string_lossy().into_owned(),
                through_dir_link.to_string_lossy().into_owned(),
                regular.to_string_lossy().into_owned(),
            ],
        );

        assert!(
            fs::symlink_metadata(&link).is_err(),
            "symlink should be unlinked"
        );
        assert!(active.exists(), "active target inside storage must remain");
        assert!(
            fs::symlink_metadata(&outside_link).is_err(),
            "symlink to outside target should be unlinked"
        );
        assert!(outside_target.exists(), "outside target must remain");
        assert!(!regular.exists(), "regular managed file should be deleted");
    }

    #[cfg(unix)]
    #[test]
    fn copy_file_bounded_refuses_symlink_and_oversize() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.pdf");
        let link = dir.path().join("link.pdf");
        let dest = dir.path().join("dest.pdf");
        fs::write(&target, b"%PDF-1.4 content").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let err = copy_file_bounded(&link, &dest, 1024).unwrap_err();
        assert!(err.to_string().contains("symlink"), "unexpected err: {err}");
        assert!(!dest.exists());

        let err = copy_file_bounded(&target, &dest, 4).unwrap_err();
        assert!(err.to_string().contains("limit"), "unexpected err: {err}");
        assert!(!dest.exists());
    }

    #[test]
    fn commit_reviewed_resumes_rejects_oversized_raw_text() {
        let db = Database::open_in_memory().unwrap();
        let item = CommitResumeItem {
            staged_path: "/nonexistent/resume.pdf".to_string(),
            file_name: "huge.pdf".to_string(),
            first_name: "Ada".to_string(),
            last_name: "Lovelace".to_string(),
            email: Some("ada@example.com".to_string()),
            phone: None,
            linkedin_url: None,
            current_title: None,
            current_company: None,
            location: None,
            highest_education: None,
            educations: vec![],
            experiences: vec![],
            total_experience_years: None,
            additional_links: vec![],
            certifications: vec![],
            languages: vec![],
            tags: None,
            update_if_duplicate: false,
            raw_text: Some("a".repeat(MAX_RAW_TEXT_BYTES + 1)),
            parse_method: None,
        };

        let result = commit_reviewed_resumes_checked(&db, &[item], None, None, false);
        assert_eq!(result.created, 0);
        assert_eq!(result.errors.len(), 1);
        assert!(
            result.errors[0].contains("raw_text exceeds"),
            "unexpected error: {:?}",
            result.errors
        );
    }

    #[test]
    fn update_existing_and_attach_resume_rolls_back_on_parse_method_error() {
        let db = Database::open_in_memory().unwrap();
        let existing = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Ada".to_string(),
                last_name: "Lovelace".to_string(),
                email: Some("ada@example.com".to_string()),
                phone: None,
                linkedin_url: None,
                current_company: Some("OldCo".to_string()),
                current_title: Some("Engineer".to_string()),
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: Some("direct".to_string()),
                tags: Some("Math".to_string()),
                notes: None,
            })
            .unwrap();

        // Force update_resume_parse_method_conn to fail after profile UPDATE and resume INSERT.
        db.write_conn()
            .execute_batch(
                "CREATE TRIGGER fail_parse_method_update
                 BEFORE UPDATE OF parse_method ON candidate_resumes
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated parse_method failure');
                 END;",
            )
            .unwrap();

        let item = CommitResumeItem {
            staged_path: "/staged/ada_v2.pdf".to_string(),
            file_name: "ada_v2.pdf".to_string(),
            first_name: "AdaUpdated".to_string(),
            last_name: "Lovelace".to_string(),
            email: Some("ada@example.com".to_string()),
            phone: None,
            linkedin_url: None,
            current_title: Some("Principal Engineer".to_string()),
            current_company: Some("NewCo".to_string()),
            location: None,
            highest_education: None,
            educations: vec![],
            experiences: vec![],
            total_experience_years: None,
            additional_links: vec![],
            certifications: vec![],
            languages: vec![],
            tags: Some("Rust".to_string()),
            update_if_duplicate: true,
            raw_text: Some("Ada resume v2 text".to_string()),
            parse_method: Some("ocr_tesseract".to_string()),
        };

        let err = update_existing_and_attach_resume(
            &db,
            &existing,
            &item,
            "ada@example.com",
            "bulk_sourcing",
            Some("Rust".to_string()),
            AttachResumeInput {
                safe_file_name: "ada_v2.pdf",
                target_path_str: "/managed/ada_v2.pdf",
                file_size: Some(42),
                raw_text: "Ada resume v2 text",
                job_id: None,
            },
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("Failed to update resume parse method"),
            "unexpected error: {err:#}"
        );

        let after_profile = db.get_candidate_profile(&existing.id).unwrap().unwrap();
        assert_eq!(after_profile.first_name, "Ada");
        assert_eq!(after_profile.current_company.as_deref(), Some("OldCo"));
        assert_eq!(after_profile.tags.as_deref(), Some("Math"));

        let resumes = db.list_resumes_for_candidate(&existing.id).unwrap();
        assert!(
            resumes.is_empty(),
            "orphan resume row must be rolled back, got {resumes:?}"
        );
    }
}
