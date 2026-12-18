use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use uuid::Uuid;

use crate::db::Database;
use crate::get_app_data_dir;

use super::super::extract::extract_texts_batch_with_audit;
use super::super::{resolve_ocr_engine, PreviewIngestResult};
use super::{build_preview_item_from_text, preview_error_item};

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

pub(super) fn cleanup_staged_file_if_managed(src_path: &Path, canonical_staging: &Path) {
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
        Some("pdf" | "docx" | "doc" | "rtf")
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
            errors.push(format!("{raw_path}: unsupported file type (use PDF, DOCX, DOC, RTF, or ZIP)"));
        }
    }

    (out, errors)
}

/// Preview and parse a batch of resumes (PDF, DOCX, DOC, or ZIP archives) without writing to DB.
pub fn preview_resume_files(db: &Database, paths: &[String]) -> PreviewIngestResult {
    let (mut files, mut errors) = expand_inputs_to_staged_files(paths);
    let orig_paths: Vec<PathBuf> = files.iter().map(|(p, _)| p.clone()).collect();
    if let Ok(staging_dir) = get_resume_staging_dir() {
        let norm_dir = staging_dir.join(Uuid::new_v4().to_string());
        super::super::extract::normalize_docs_batch_to_dir(&mut files, &norm_dir);
        if let Ok(canonical_staging) = staging_dir.canonicalize().or(Ok::<_, std::io::Error>(staging_dir.clone())) {
            for (old_p, (new_p, _)) in orig_paths.iter().zip(files.iter()) {
                if old_p != new_p {
                    cleanup_staged_file_if_managed(old_p, &canonical_staging);
                }
            }
        }
    }
    let mut items = Vec::new();
    let mut seen_emails: HashSet<String> = HashSet::new();

    let engine = resolve_ocr_engine(db);
    let path_refs: Vec<&Path> = files.iter().map(|(p, _)| p.as_path()).collect();
    let extracted_results = extract_texts_batch_with_audit(&path_refs, engine);

    for ((file_path, display_name), extracted) in files.into_iter().zip(extracted_results) {
        let id = Uuid::new_v4().to_string();
        let staged_path = file_path.to_string_lossy().to_string();
        match extracted {
            Ok((raw_text, parse_method, extra_audit_flags)) => {
                let mut item = build_preview_item_from_text(
                    db,
                    id,
                    staged_path,
                    display_name,
                    raw_text,
                    parse_method.to_string(),
                    Some(&mut seen_emails),
                );
                item.audit_flags.extend(extra_audit_flags);
                if item.status == "error" {
                    if let Some(ref msg) = item.error_message {
                        errors.push(format!("{}: {msg}", item.file_name));
                    }
                }
                items.push(item);
            }
            Err(err) => {
                errors.push(format!("{display_name}: {err}"));
                items.push(preview_error_item(
                    id,
                    staged_path,
                    display_name,
                    String::new(),
                    engine.as_str().to_string(),
                    err.to_string(),
                ));
            }
        }
    }

    PreviewIngestResult { items, errors }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[test]
    fn test_is_supported_resume_ext() {
        assert!(is_supported_resume_ext(Path::new("resume.rtf")));
        assert!(is_supported_resume_ext(Path::new("resume.RTF")));
        assert!(is_supported_resume_ext(Path::new("resume.pdf")));
        assert!(is_supported_resume_ext(Path::new("resume.docx")));
        assert!(is_supported_resume_ext(Path::new("resume.doc")));

        assert!(!is_supported_resume_ext(Path::new("resume.txt")));
        assert!(!is_supported_resume_ext(Path::new("resume.zip")));
        assert!(!is_supported_resume_ext(Path::new("resume")));
    }

    #[test]
    fn test_expand_inputs_to_staged_files_rtf_and_zip() {
        let temp_dir = std::env::temp_dir().join(format!("localats_staging_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();

        let rtf_path = temp_dir.join("candidate.rtf");
        fs::write(&rtf_path, b"{\\rtf1\\ansi Hello}").unwrap();

        let txt_path = temp_dir.join("notes.txt");
        fs::write(&txt_path, b"plain text").unwrap();

        let zip_path = temp_dir.join("batch.zip");
        {
            let zip_file = fs::File::create(&zip_path).unwrap();
            let mut writer = ZipWriter::new(zip_file);
            writer
                .start_file("nested/archived_resume.rtf", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"{\\rtf1\\ansi Archived}").unwrap();
            writer
                .start_file("ignored.txt", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"ignored").unwrap();
            writer.finish().unwrap();
        }

        let inputs = vec![
            rtf_path.to_string_lossy().to_string(),
            zip_path.to_string_lossy().to_string(),
            txt_path.to_string_lossy().to_string(),
        ];

        let (staged, errors) = expand_inputs_to_staged_files(&inputs);

        assert_eq!(staged.len(), 2);
        assert_eq!(staged[0].0, rtf_path);
        assert_eq!(staged[0].1, "candidate.rtf");
        assert_eq!(staged[1].1, "archived_resume.rtf");
        assert!(staged[1].0.exists());

        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("unsupported file type"));

        if let Ok(staging_dir) = get_resume_staging_dir() {
            let canonical_staging = staging_dir.canonicalize().unwrap_or(staging_dir);
            cleanup_staged_file_if_managed(&staged[1].0, &canonical_staging);
        }
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
