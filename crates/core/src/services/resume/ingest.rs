use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use anyhow::{Context, Result};
use uuid::Uuid;

use crate::db::Database;
use crate::get_app_data_dir;
use crate::models::{
    CandidateProfile, CandidateResume, NewCandidateProfile, NewJobApplication,
    UpdateCandidateProfile,
};

use super::{
    extract_text_from_file_with_method, extract_text_from_file_with_ocr,
    extract_texts_batch_with_method, has_usable_resume_text,
    parse_candidate_metadata_with_aliases, resolve_ocr_engine, run_ocr_fallback_with_method,
    CommitIngestResult, CommitResumeItem, IngestedCandidateRecord, OcrEngine, ParsedResume,
    PreviewIngestResult, ResumePreviewItem,
};

/// Directory where resumes are stored locally on the user's filesystem
pub fn get_resume_storage_dir() -> Result<PathBuf> {
    let mut dir = get_app_data_dir();
    dir.push("resumes");
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create resume storage directory at {:?}", dir))?;
    Ok(dir)
}

/// Directory where incoming resume uploads and extracted ZIP archives are staged
pub fn get_resume_staging_dir() -> Result<PathBuf> {
    let mut dir = get_app_data_dir();
    dir.push("staging");
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create staging directory at {:?}", dir))?;
    Ok(dir)
}

/// Remove staged files and empty batch directories older than `max_age`.
pub fn cleanup_stale_staging_dirs(max_age: Duration) {
    let Ok(staging_dir) = get_resume_staging_dir() else {
        return;
    };
    let Ok(entries) = fs::read_dir(&staging_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age >= max_age {
            if meta.is_dir() {
                let _ = fs::remove_dir_all(&path);
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }
}

fn cleanup_staged_file_if_managed(src_path: &Path, canonical_staging: &Path) {
    let Ok(canonical_src) = src_path.canonicalize() else {
        return;
    };
    if canonical_src.starts_with(canonical_staging) {
        let mut dir = canonical_src.parent().map(Path::to_path_buf);
        let _ = fs::remove_file(&canonical_src);
        while let Some(current) = dir {
            if current == canonical_staging {
                break;
            }
            if fs::remove_dir(&current).is_err() {
                break;
            }
            dir = current.parent().map(Path::to_path_buf);
        }
    }
}

fn is_supported_resume_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("pdf" | "docx" | "doc")
    )
}

fn expand_inputs_to_staged_files(paths: &[String]) -> (Vec<(PathBuf, String)>, Vec<String>) {
    const MAX_ZIP_ENTRIES: usize = 100;
    const MAX_ENTRY_BYTES: u64 = 25 * 1024 * 1024;

    let mut out = Vec::new();
    let mut errors = Vec::new();

    for raw_path in paths {
        let path = Path::new(raw_path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        if ext == "zip" {
            let file = match fs::File::open(path) {
                Ok(f) => f,
                Err(err) => {
                    errors.push(format!("{raw_path}: {err}"));
                    continue;
                }
            };
            let mut archive = match zip::ZipArchive::new(file) {
                Ok(a) => a,
                Err(err) => {
                    errors.push(format!("{raw_path}: invalid zip ({err})"));
                    continue;
                }
            };
            let staging_dir = match get_resume_staging_dir() {
                Ok(d) => d.join(Uuid::new_v4().to_string()),
                Err(err) => {
                    errors.push(format!("{raw_path}: {err}"));
                    continue;
                }
            };
            if let Err(err) = fs::create_dir_all(&staging_dir) {
                errors.push(format!("{raw_path}: {err}"));
                continue;
            }

            let mut extracted_count = 0usize;
            for idx in 0..archive.len() {
                if extracted_count >= MAX_ZIP_ENTRIES {
                    errors.push(format!(
                        "{raw_path}: stopped after {MAX_ZIP_ENTRIES} resumes"
                    ));
                    break;
                }
                let entry = match archive.by_index(idx) {
                    Ok(e) => e,
                    Err(_) => continue,
                };
                if entry.is_dir() {
                    continue;
                }
                let entry_name = entry.name().to_string();
                if entry_name.starts_with("__MACOSX/")
                    || entry_name.split('/').any(|part| part.starts_with('.'))
                {
                    continue;
                }
                let entry_path = Path::new(&entry_name);
                if !is_supported_resume_ext(entry_path) {
                    continue;
                }
                if entry.size() > MAX_ENTRY_BYTES {
                    errors.push(format!("{entry_name}: exceeds 25 MB limit"));
                    continue;
                }
                let base_name = entry_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("resume.pdf")
                    .to_string();
                let target = staging_dir.join(format!("{}_{}", idx, base_name));
                let mut bytes = Vec::with_capacity(entry.size().min(MAX_ENTRY_BYTES) as usize);
                let mut limited = entry.take(MAX_ENTRY_BYTES + 1);
                if let Err(err) = limited.read_to_end(&mut bytes) {
                    errors.push(format!("{entry_name}: {err}"));
                    continue;
                }
                if bytes.len() as u64 > MAX_ENTRY_BYTES {
                    errors.push(format!("{entry_name}: exceeds 25 MB limit"));
                    continue;
                }
                if let Err(err) = fs::write(&target, &bytes) {
                    errors.push(format!("{entry_name}: {err}"));
                    continue;
                }
                out.push((target, base_name));
                extracted_count += 1;
            }
        } else if is_supported_resume_ext(path) {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("resume.pdf")
                .to_string();
            out.push((path.to_path_buf(), name));
        } else {
            errors.push(format!("{raw_path}: unsupported file type (use PDF, DOCX, DOC, or ZIP)"));
        }
    }

    (out, errors)
}

/// Preview and parse a batch of resumes (PDF, DOCX, DOC, or ZIP archives) without writing to DB.
pub fn preview_resume_files(db: &Database, paths: &[String]) -> PreviewIngestResult {
    let (files, mut errors) = expand_inputs_to_staged_files(paths);
    let mut items = Vec::new();
    let mut seen_emails: HashSet<String> = HashSet::new();

    let path_refs: Vec<&Path> = files.iter().map(|(p, _)| p.as_path()).collect();
    let extracted_results = extract_texts_batch_with_method(&path_refs, resolve_ocr_engine(db));

    for ((file_path, display_name), extracted) in files.into_iter().zip(extracted_results) {
        let id = Uuid::new_v4().to_string();
        match extracted {
            Ok((raw_text, parse_method)) => {
                if !has_usable_resume_text(&raw_text) {
                    let msg = "No readable text extracted (possibly a scanned or image-only PDF)".to_string();
                    errors.push(format!("{display_name}: {msg}"));
                    items.push(ResumePreviewItem {
                        id,
                        staged_path: file_path.to_string_lossy().to_string(),
                        file_name: display_name,
                        first_name: String::new(),
                        last_name: String::new(),
                        email: None,
                        phone: None,
                        linkedin_url: None,
                        current_title: None,
                        current_company: None,
                        location: None,
                        highest_education: None,
                        educations: Vec::new(),
                        experiences: Vec::new(),
                        total_experience_years: None,
                        additional_links: Vec::new(),
                        certifications: Vec::new(),
                        languages: Vec::new(),
                        audit_flags: Vec::new(),
                        tags: String::new(),
                        raw_text_len: raw_text.len(),
                        raw_text,
                        parse_method: parse_method.to_string(),
                        status: "error".to_string(),
                        duplicate_candidate_id: None,
                        error_message: Some(msg),
                    });
                    continue;
                }

                let aliases = db.list_skill_aliases().unwrap_or_default();
                let parsed = parse_candidate_metadata_with_aliases(&raw_text, &display_name, &aliases);
                let mut status = "ready".to_string();
                let mut duplicate_candidate_id = None;
                let mut error_message = None;

                if let Some(ref email) = parsed.email {
                    let norm_email = email.trim().to_lowercase();
                    if let Ok(Some(existing)) = db.get_candidate_by_email(&norm_email) {
                        status = "duplicate".to_string();
                        duplicate_candidate_id = Some(existing.id);
                    } else if !seen_emails.insert(norm_email) {
                        status = "duplicate".to_string();
                        error_message = Some("Duplicate email in this upload batch".to_string());
                    }
                } else {
                    status = "missing_email".to_string();
                }

                let highest_education = parsed.educations.first().map(|e| e.canonical.clone());
                items.push(ResumePreviewItem {
                    id,
                    staged_path: file_path.to_string_lossy().to_string(),
                    file_name: display_name,
                    first_name: parsed.first_name,
                    last_name: parsed.last_name,
                    email: parsed.email,
                    phone: parsed.phone,
                    linkedin_url: parsed.linkedin_url,
                    current_title: parsed.current_title,
                    current_company: parsed.current_company,
                    location: parsed.location,
                    highest_education,
                    educations: parsed.educations,
                    experiences: parsed.experiences,
                    total_experience_years: parsed.total_experience_years,
                    additional_links: parsed.additional_links,
                    certifications: parsed.certifications,
                    languages: parsed.languages,
                    audit_flags: parsed.audit_flags,
                    tags: parsed.tags.join(", "),
                    raw_text_len: raw_text.len(),
                    raw_text,
                    parse_method: parse_method.to_string(),
                    status,
                    duplicate_candidate_id,
                    error_message,
                });
            }
            Err(err) => {
                errors.push(format!("{display_name}: {err}"));
                items.push(ResumePreviewItem {
                    id,
                    staged_path: file_path.to_string_lossy().to_string(),
                    file_name: display_name,
                    first_name: String::new(),
                    last_name: String::new(),
                    email: None,
                    phone: None,
                    linkedin_url: None,
                    current_title: None,
                    current_company: None,
                    location: None,
                    highest_education: None,
                    educations: Vec::new(),
                    experiences: Vec::new(),
                    total_experience_years: None,
                    additional_links: Vec::new(),
                    certifications: Vec::new(),
                    languages: Vec::new(),
                    audit_flags: Vec::new(),
                    tags: String::new(),
                    raw_text: String::new(),
                    raw_text_len: 0,
                    parse_method: "digital".to_string(),
                    status: "error".to_string(),
                    duplicate_candidate_id: None,
                    error_message: Some(err.to_string()),
                });
            }
        }
    }

    PreviewIngestResult { items, errors }
}

/// Re-extract and re-parse a single staged resume using the requested OCR engine.
pub fn reparse_staged_resume(
    db: &Database,
    staged_path: &str,
    file_name: &str,
    ocr_engine: &str,
) -> ResumePreviewItem {
    let path = Path::new(staged_path);
    let engine = OcrEngine::from_str_lossy(ocr_engine);
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));

    let extracted = if is_pdf && engine != OcrEngine::Off {
        run_ocr_fallback_with_method(path, engine)
            .map(|(t, m)| Ok((t, m)))
            .unwrap_or_else(|| extract_text_from_file_with_method(path, engine))
    } else {
        extract_text_from_file_with_method(path, engine)
    };

    let id = Uuid::new_v4().to_string();
    match extracted {
        Ok((raw_text, parse_method)) => {
            if !has_usable_resume_text(&raw_text) {
                return ResumePreviewItem {
                    id,
                    staged_path: staged_path.to_string(),
                    file_name: file_name.to_string(),
                    first_name: String::new(),
                    last_name: String::new(),
                    email: None,
                    phone: None,
                    linkedin_url: None,
                    current_title: None,
                    current_company: None,
                    location: None,
                    highest_education: None,
                    educations: Vec::new(),
                    experiences: Vec::new(),
                    total_experience_years: None,
                    additional_links: Vec::new(),
                    certifications: Vec::new(),
                    languages: Vec::new(),
                    audit_flags: Vec::new(),
                    tags: String::new(),
                    raw_text_len: raw_text.len(),
                    raw_text,
                    parse_method: parse_method.to_string(),
                    status: "error".to_string(),
                    duplicate_candidate_id: None,
                    error_message: Some(
                        "No readable text extracted (possibly a scanned or image-only PDF)".to_string(),
                    ),
                };
            }

            let aliases = db.list_skill_aliases().unwrap_or_default();
            let parsed = parse_candidate_metadata_with_aliases(&raw_text, file_name, &aliases);
            let mut status = "ready".to_string();
            let mut duplicate_candidate_id = None;
            if let Some(ref email) = parsed.email {
                let norm = email.trim().to_lowercase();
                if let Ok(Some(existing)) = db.get_candidate_by_email(&norm) {
                    status = "duplicate".to_string();
                    duplicate_candidate_id = Some(existing.id);
                }
            } else {
                status = "missing_email".to_string();
            }

            let highest_education = parsed.educations.first().map(|e| e.canonical.clone());
            ResumePreviewItem {
                id,
                staged_path: staged_path.to_string(),
                file_name: file_name.to_string(),
                first_name: parsed.first_name,
                last_name: parsed.last_name,
                email: parsed.email,
                phone: parsed.phone,
                linkedin_url: parsed.linkedin_url,
                current_title: parsed.current_title,
                current_company: parsed.current_company,
                location: parsed.location,
                highest_education,
                educations: parsed.educations,
                experiences: parsed.experiences,
                total_experience_years: parsed.total_experience_years,
                additional_links: parsed.additional_links,
                certifications: parsed.certifications,
                languages: parsed.languages,
                audit_flags: parsed.audit_flags,
                tags: parsed.tags.join(", "),
                raw_text_len: raw_text.len(),
                raw_text,
                parse_method: parse_method.to_string(),
                status,
                duplicate_candidate_id,
                error_message: None,
            }
        }
        Err(err) => ResumePreviewItem {
            id,
            staged_path: staged_path.to_string(),
            file_name: file_name.to_string(),
            first_name: String::new(),
            last_name: String::new(),
            email: None,
            phone: None,
            linkedin_url: None,
            current_title: None,
            current_company: None,
            location: None,
            highest_education: None,
            educations: Vec::new(),
            experiences: Vec::new(),
            total_experience_years: None,
            additional_links: Vec::new(),
            certifications: Vec::new(),
            languages: Vec::new(),
            audit_flags: Vec::new(),
            tags: String::new(),
            raw_text: String::new(),
            raw_text_len: 0,
            parse_method: engine.as_str().to_string(),
            status: "error".to_string(),
            duplicate_candidate_id: None,
            error_message: Some(err.to_string()),
        },
    }
}

/// Re-extract and re-parse an already-ingested candidate resume, updating its stored text and profile metadata.
pub fn reparse_candidate_resume(
    db: &Database,
    candidate_id: i64,
    resume_id: i64,
    ocr_engine: &str,
) -> Result<crate::services::ats::CandidateDetails> {
    let details = crate::services::ats::get_candidate_details(db, candidate_id)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("Candidate not found"))?;
    let target_resume = details
        .resumes
        .iter()
        .find(|r| r.id == resume_id)
        .ok_or_else(|| anyhow::anyhow!("Resume not found for candidate"))?;

    let path = Path::new(&target_resume.file_path);
    let engine = OcrEngine::from_str_lossy(ocr_engine);
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));

    let (raw_text, parse_method) = if is_pdf && engine != OcrEngine::Off {
        match run_ocr_fallback_with_method(path, engine) {
            Some(pair) => pair,
            None => extract_text_from_file_with_method(path, engine)?,
        }
    } else {
        extract_text_from_file_with_method(path, engine)?
    };

    db.update_resume_raw_text(resume_id, &raw_text, parse_method)?;
    let aliases = db.list_skill_aliases().unwrap_or_default();
    let parsed = parse_candidate_metadata_with_aliases(&raw_text, &target_resume.file_name, &aliases);
    let existing = &details.profile;

    let highest_education = parsed
        .educations
        .first()
        .map(|e| e.canonical.clone())
        .or_else(|| existing.highest_education.clone());
    let educations_json = if parsed.educations.is_empty() {
        existing.educations_json.clone()
    } else {
        serde_json::to_string(&parsed.educations).ok()
    };
    let experiences_json = if parsed.experiences.is_empty() {
        existing.experiences_json.clone()
    } else {
        serde_json::to_string(&parsed.experiences).ok()
    };
    let additional_links_json = if parsed.additional_links.is_empty() {
        existing.additional_links_json.clone()
    } else {
        serde_json::to_string(&parsed.additional_links).ok()
    };
    let certifications_json = if parsed.certifications.is_empty() {
        existing.certifications_json.clone()
    } else {
        serde_json::to_string(&parsed.certifications).ok()
    };
    let languages_json = if parsed.languages.is_empty() {
        existing.languages_json.clone()
    } else {
        serde_json::to_string(&parsed.languages).ok()
    };

    db.update_candidate_profile(
        candidate_id,
        &UpdateCandidateProfile {
            first_name: if parsed.first_name.trim().is_empty() {
                existing.first_name.clone()
            } else {
                parsed.first_name
            },
            last_name: parsed.last_name,
            email: parsed.email.or_else(|| existing.email.clone()),
            phone: parsed.phone.or_else(|| existing.phone.clone()),
            linkedin_url: parsed.linkedin_url.or_else(|| existing.linkedin_url.clone()),
            current_company: parsed.current_company.or_else(|| existing.current_company.clone()),
            current_title: parsed.current_title.or_else(|| existing.current_title.clone()),
            location: parsed.location.or_else(|| existing.location.clone()),
            highest_education,
            educations_json,
            total_experience_years: parsed
                .total_experience_years
                .or(existing.total_experience_years),
            experiences_json,
            additional_links_json,
            certifications_json,
            languages_json,
            source: Some(existing.source.clone()),
            tags: if parsed.tags.is_empty() {
                existing.tags.clone()
            } else {
                Some(parsed.tags.join(", "))
            },
            notes: existing.notes.clone(),
            status: None,
        },
    )?;

    crate::services::ats::get_candidate_details(db, candidate_id)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("Candidate not found"))
}

/// Commit reviewed resume items into SQLite, copying files into managed storage and optionally submitting to a job.
pub fn commit_reviewed_resumes(
    db: &Database,
    items: &[CommitResumeItem],
    source_override: Option<&str>,
    job_id: Option<i64>,
) -> CommitIngestResult {
    commit_reviewed_resumes_checked(db, items, source_override, job_id, false)
}

/// Returns `true` when `path` resolves inside the managed resume staging directory.
pub fn is_in_staging_dir(path: &Path) -> bool {
    let Ok(staging) = get_resume_staging_dir() else {
        return false;
    };
    let canonical_staging = staging.canonicalize().unwrap_or(staging);
    match path.canonicalize() {
        Ok(canonical_src) => canonical_src.starts_with(&canonical_staging),
        Err(_) => false,
    }
}

/// Commit reviewed resume items, optionally requiring that every `staged_path` resides in the managed staging directory.
pub fn commit_reviewed_resumes_checked(
    db: &Database,
    items: &[CommitResumeItem],
    source_override: Option<&str>,
    job_id: Option<i64>,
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
        .and_then(|d| d.canonicalize().ok().or(Some(d)));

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

        let unique_filename = format!("{}_{}", Uuid::new_v4(), item.file_name);
        let target_path = storage_dir.join(&unique_filename);
        if let Err(err) = fs::copy(src_path, &target_path) {
            errors.push(format!("{}: failed to store file ({})", item.file_name, err));
            continue;
        }
        let file_size = fs::metadata(&target_path).map(|m| m.len() as i64).ok();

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

        let profile_res: Result<(CandidateProfile, bool, bool)> = (|| {
            if let Some(ref email) = normalized_email {
                if let Some(existing) = db.get_candidate_by_email(email)? {
                    if !item.update_if_duplicate {
                        return Ok((existing, false, true));
                    }
                    let highest_education = item
                        .highest_education
                        .clone()
                        .or_else(|| item.educations.first().map(|e| e.canonical.clone()))
                        .or_else(|| existing.highest_education.clone());
                    let educations_json = if item.educations.is_empty() {
                        existing.educations_json.clone()
                    } else {
                        serde_json::to_string(&item.educations).ok()
                    };
                    let experiences_json = if item.experiences.is_empty() {
                        existing.experiences_json.clone()
                    } else {
                        serde_json::to_string(&item.experiences).ok()
                    };
                    let additional_links_json = if item.additional_links.is_empty() {
                        existing.additional_links_json.clone()
                    } else {
                        serde_json::to_string(&item.additional_links).ok()
                    };
                    let certifications_json = if item.certifications.is_empty() {
                        existing.certifications_json.clone()
                    } else {
                        serde_json::to_string(&item.certifications).ok()
                    };
                    let languages_json = if item.languages.is_empty() {
                        existing.languages_json.clone()
                    } else {
                        serde_json::to_string(&item.languages).ok()
                    };
                    let upd = db.update_candidate_profile(
                        existing.id,
                        &UpdateCandidateProfile {
                            first_name: item.first_name.clone(),
                            last_name: item.last_name.clone(),
                            email: Some(email.clone()),
                            phone: item.phone.clone().or(existing.phone.clone()),
                            linkedin_url: item.linkedin_url.clone().or(existing.linkedin_url.clone()),
                            current_company: item.current_company.clone().or(existing.current_company.clone()),
                            current_title: item.current_title.clone().or(existing.current_title.clone()),
                            location: item.location.clone().or(existing.location.clone()),
                            highest_education,
                            educations_json,
                            total_experience_years: item
                                .total_experience_years
                                .or(existing.total_experience_years),
                            experiences_json,
                            additional_links_json,
                            certifications_json,
                            languages_json,
                            source: Some(source_str.clone()),
                            tags: clean_tags.clone().or(existing.tags.clone()),
                            notes: existing.notes.clone(),
                            status: None,
                        },
                    )?;
                    return Ok((upd, false, false));
                }
            }

            let highest_education = item
                .highest_education
                .clone()
                .or_else(|| item.educations.first().map(|e| e.canonical.clone()));
            let educations_json = if item.educations.is_empty() {
                None
            } else {
                serde_json::to_string(&item.educations).ok()
            };
            let experiences_json = if item.experiences.is_empty() {
                None
            } else {
                serde_json::to_string(&item.experiences).ok()
            };
            let additional_links_json = if item.additional_links.is_empty() {
                None
            } else {
                serde_json::to_string(&item.additional_links).ok()
            };
            let certifications_json = if item.certifications.is_empty() {
                None
            } else {
                serde_json::to_string(&item.certifications).ok()
            };
            let languages_json = if item.languages.is_empty() {
                None
            } else {
                serde_json::to_string(&item.languages).ok()
            };
            let created_profile = db.create_candidate_profile(&NewCandidateProfile {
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
                educations_json,
                total_experience_years: item.total_experience_years,
                experiences_json,
                additional_links_json,
                certifications_json,
                languages_json,
                source: Some(source_str.clone()),
                tags: clean_tags.clone(),
                notes: Some(format!("Ingested from {} ({} chars).", item.file_name, raw_text.len())),
            })?;
            Ok((created_profile, true, false))
        })();

        let (profile, was_created, was_skipped) = match profile_res {
            Ok(v) => v,
            Err(err) => {
                let _ = fs::remove_file(&target_path);
                errors.push(format!("{}: {}", item.file_name, err));
                continue;
            }
        };

        if was_skipped {
            let _ = fs::remove_file(&target_path);
            if let Some(ref staging) = canonical_staging {
                cleanup_staged_file_if_managed(src_path, staging);
            }
            skipped += 1;
            continue;
        }

        if was_created {
            created += 1;
        } else {
            updated += 1;
        }

        let mut resume = match db.add_resume(
            profile.id,
            &item.file_name,
            target_path.to_str().unwrap_or(""),
            file_size,
            Some(&raw_text),
        ) {
            Ok(r) => r,
            Err(err) => {
                errors.push(format!("{}: {}", item.file_name, err));
                continue;
            }
        };
        if let Some(ref method) = item.parse_method {
            let _ = db.update_resume_parse_method(resume.id, method);
            resume.parse_method = method.clone();
        }

        if let Some(ref staging) = canonical_staging {
            cleanup_staged_file_if_managed(src_path, staging);
        }

        if let Some(jid) = job_id {
            if db
                .submit_candidate_to_job(&NewJobApplication {
                    job_id: jid,
                    candidate_profile_id: profile.id,
                    current_stage_id: None,
                    stage_position: Some(0),
                    rating: Some(4),
                    status: Some("active".to_string()),
                })
                .is_ok()
            {
                submitted += 1;
            }
        }

        ingested.push(IngestedCandidateRecord { profile, resume });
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
pub fn ingest_resume_file(db: &Database, file_path: &Path) -> Result<(CandidateProfile, CandidateResume)> {
    let original_name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("resume.pdf");

    let file_size = fs::metadata(file_path).map(|m| m.len() as i64).ok();

    // 1. Extract text from PDF / DOCX / DOC
    let raw_text = extract_text_from_file_with_ocr(file_path, resolve_ocr_engine(db))?;
    if !has_usable_resume_text(&raw_text) {
        anyhow::bail!("No readable text extracted (possibly a scanned or image-only PDF)");
    }

    // 2. Parse candidate metadata
    let aliases = db.list_skill_aliases().unwrap_or_default();
    let parsed = parse_candidate_metadata_with_aliases(&raw_text, original_name, &aliases);

    // 3. Save copy to persistent resume directory
    let storage_dir = get_resume_storage_dir()?;
    let unique_filename = format!("{}_{}", Uuid::new_v4(), original_name);
    let target_path = storage_dir.join(&unique_filename);
    fs::copy(file_path, &target_path)
        .with_context(|| format!("Failed to copy resume to {:?}", target_path))?;

    // 4. Create or find Candidate Profile
    let profile = if let Some(ref email) = parsed.email {
        if let Some(existing) = db.get_candidate_by_email(email)? {
            existing
        } else {
            create_profile_from_parsed(db, &parsed)?
        }
    } else {
        create_profile_from_parsed(db, &parsed)?
    };

    // 5. Insert Candidate Resume Record
    let resume = db.add_resume(
        profile.id,
        original_name,
        target_path.to_str().unwrap_or(""),
        file_size,
        Some(&raw_text),
    )?;

    Ok((profile, resume))
}

fn create_profile_from_parsed(db: &Database, parsed: &ParsedResume) -> Result<CandidateProfile> {
    let tags_str = if parsed.tags.is_empty() {
        None
    } else {
        Some(parsed.tags.join(", "))
    };

    let highest_education = parsed.educations.first().map(|e| e.canonical.clone());
    let educations_json = if parsed.educations.is_empty() {
        None
    } else {
        serde_json::to_string(&parsed.educations).ok()
    };
    let experiences_json = if parsed.experiences.is_empty() {
        None
    } else {
        serde_json::to_string(&parsed.experiences).ok()
    };
    let additional_links_json = if parsed.additional_links.is_empty() {
        None
    } else {
        serde_json::to_string(&parsed.additional_links).ok()
    };
    let certifications_json = if parsed.certifications.is_empty() {
        None
    } else {
        serde_json::to_string(&parsed.certifications).ok()
    };
    let languages_json = if parsed.languages.is_empty() {
        None
    } else {
        serde_json::to_string(&parsed.languages).ok()
    };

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
        educations_json,
        total_experience_years: parsed.total_experience_years,
        experiences_json,
        additional_links_json,
        certifications_json,
        languages_json,
        source: Some("resume_ingestion".to_string()),
        tags: tags_str,
        notes: Some(format!("Auto-ingested from resume ({} characters extracted).", parsed.raw_text.len())),
    };

    db.create_candidate_profile(&new_profile)
}

/// Launch the external system PDF viewer (Chrome, Edge, Preview, Evince, etc.)
pub fn open_resume_in_external_viewer(resume_path: &Path) -> Result<()> {
    if !resume_path.exists() {
        anyhow::bail!("Resume file does not exist at {:?}", resume_path);
    }
    open::that(resume_path)
        .with_context(|| format!("Failed to launch external viewer for {:?}", resume_path))?;
    Ok(())
}

/// Delete resume files that live inside LocalATS's managed resume storage directory.
pub fn delete_stored_resume_files(paths: &[String]) {
    let Ok(storage_dir) = get_resume_storage_dir() else {
        return;
    };
    let canonical_storage = storage_dir.canonicalize().unwrap_or(storage_dir);

    for raw in paths {
        let path = Path::new(raw);
        if !path.exists() {
            continue;
        }
        let canonical = match path.canonicalize() {
            Ok(p) => p,
            Err(_) => continue,
        };
        if canonical.starts_with(&canonical_storage) {
            let _ = fs::remove_file(canonical);
        }
    }
}
