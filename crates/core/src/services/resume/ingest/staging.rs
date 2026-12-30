use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use uuid::Uuid;

use crate::db::Database;
use crate::get_app_data_dir;
use crate::services::files;

use super::super::extract::extract_texts_batch_with_audit;
use super::super::{resolve_ocr_engine, PreviewIngestResult};
use super::{build_preview_item_from_text, preview_error_item, sanitize_resume_filename};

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
    files::cleanup_stale_dirs(&staging_dir, max_age);
}

/// Returns `true` when `path` resolves inside the managed resume staging directory.
pub fn is_in_staging_dir(path: &Path) -> bool {
    let Ok(staging) = get_resume_staging_dir() else {
        return false;
    };
    files::is_in_dir(path, &staging)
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

pub(super) fn is_supported_resume_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("pdf" | "docx" | "doc" | "rtf")
    )
}

fn stream_copy_bounded<R: Read>(mut reader: R, dest: &Path, max_bytes: u64) -> Result<Option<u64>> {
    let parent = dest
        .parent()
        .ok_or_else(|| anyhow::anyhow!("destination path has no parent directory: {:?}", dest))?;
    let tmp_path = parent.join(format!(".staging-{}.tmp", Uuid::new_v4()));
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;
    let copy_res = std::io::copy(
        &mut reader.by_ref().take(max_bytes.saturating_add(1)),
        &mut out,
    );
    drop(out);
    match copy_res {
        Ok(copied) if copied <= max_bytes => {
            if let Err(err) = fs::rename(&tmp_path, dest) {
                let _ = fs::remove_file(&tmp_path);
                return Err(err.into());
            }
            Ok(Some(copied))
        }
        Ok(_) => {
            let _ = fs::remove_file(&tmp_path);
            Ok(None)
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err.into())
        }
    }
}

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

fn copy_file_to_staging_bounded(src: &Path, dest: &Path, max_bytes: u64) -> Result<()> {
    validate_regular_non_symlink(src, max_bytes)?;
    let file = fs::File::open(src)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        anyhow::bail!("not a regular file");
    }
    if meta.len() > max_bytes {
        anyhow::bail!("exceeds {} MB limit", max_bytes / (1024 * 1024));
    }
    if stream_copy_bounded(file, dest, max_bytes)?.is_none() {
        anyhow::bail!("exceeds {} MB limit", max_bytes / (1024 * 1024));
    }
    Ok(())
}

fn expand_inputs_to_staged_files(paths: &[String]) -> (Vec<(PathBuf, String)>, Vec<String>) {
    expand_inputs_to_staged_files_in(paths, None)
}

fn expand_inputs_to_staged_files_in(
    paths: &[String],
    staging_root_override: Option<&Path>,
) -> (Vec<(PathBuf, String)>, Vec<String>) {
    const MAX_ZIP_ENTRIES: usize = 100;
    const MAX_INSPECTED_ZIP_ENTRIES: usize = 1_000;
    const MAX_ENTRY_BYTES: u64 = 25 * 1024 * 1024;
    const MAX_TOTAL_ZIP_BYTES: u64 = 128 * 1024 * 1024;

    let resolve_staging_root = || -> Result<PathBuf> {
        match staging_root_override {
            Some(dir) => {
                fs::create_dir_all(dir)
                    .with_context(|| format!("Failed to create staging directory at {:?}", dir))?;
                Ok(dir.to_path_buf())
            }
            None => get_resume_staging_dir(),
        }
    };

    let mut out = Vec::new();
    let mut errors = Vec::new();
    let mut direct_staging_dir: Option<PathBuf> = None;
    let mut direct_index = 0usize;

    for raw_path in paths {
        let path = Path::new(raw_path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        if ext == "zip" {
            if let Err(err) = validate_regular_non_symlink(path, MAX_TOTAL_ZIP_BYTES) {
                errors.push(format!("{raw_path}: {err}"));
                continue;
            }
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
            let mut zip_staging_dir: Option<PathBuf> = None;

            let mut extracted_count = 0usize;
            let mut total_extracted_bytes = 0u64;
            for idx in 0..archive.len() {
                if idx >= MAX_INSPECTED_ZIP_ENTRIES {
                    errors.push(format!(
                        "{raw_path}: stopped after inspecting {MAX_INSPECTED_ZIP_ENTRIES} zip entries"
                    ));
                    break;
                }
                if extracted_count >= MAX_ZIP_ENTRIES {
                    errors.push(format!(
                        "{raw_path}: stopped after {MAX_ZIP_ENTRIES} resumes"
                    ));
                    break;
                }
                if total_extracted_bytes >= MAX_TOTAL_ZIP_BYTES {
                    errors.push(format!(
                        "{raw_path}: stopped after 128 MB cumulative decompressed limit"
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
                let Ok(entry_name) = entry.name() else {
                    continue;
                };
                let entry_name = entry_name.into_owned();
                let normalized_entry = entry_name.replace('\\', "/");
                if normalized_entry.starts_with("__MACOSX/")
                    || normalized_entry
                        .split('/')
                        .any(|part| part.starts_with('.'))
                {
                    continue;
                }
                let entry_path = Path::new(&normalized_entry);
                if !is_supported_resume_ext(entry_path) {
                    continue;
                }
                if entry.size() > MAX_ENTRY_BYTES {
                    errors.push(format!("{entry_name}: exceeds 25 MB limit"));
                    continue;
                }
                let remaining = MAX_TOTAL_ZIP_BYTES.saturating_sub(total_extracted_bytes);
                if entry.size() > remaining {
                    errors.push(format!(
                        "{raw_path}: stopped after 128 MB cumulative decompressed limit"
                    ));
                    break;
                }
                let staging_dir = match zip_staging_dir {
                    Some(ref dir) => dir.clone(),
                    None => match resolve_staging_root().and_then(|d| {
                        let batch = d.join(Uuid::new_v4().to_string());
                        fs::create_dir_all(&batch)?;
                        Ok(batch)
                    }) {
                        Ok(dir) => {
                            zip_staging_dir = Some(dir.clone());
                            dir
                        }
                        Err(err) => {
                            errors.push(format!("{raw_path}: {err}"));
                            break;
                        }
                    },
                };
                let raw_base = normalized_entry
                    .rsplit('/')
                    .find(|part| !part.is_empty())
                    .unwrap_or("resume.pdf");
                let base_name = sanitize_resume_filename(raw_base, "resume.pdf");
                let target = staging_dir.join(format!("{}_{}", idx, base_name));
                let read_cap = MAX_ENTRY_BYTES.min(remaining);
                match stream_copy_bounded(entry, &target, read_cap) {
                    Ok(Some(copied)) => {
                        total_extracted_bytes += copied;
                        out.push((target, base_name));
                        extracted_count += 1;
                    }
                    Ok(None) => {
                        if remaining < MAX_ENTRY_BYTES {
                            errors.push(format!(
                                "{raw_path}: stopped after 128 MB cumulative decompressed limit"
                            ));
                            break;
                        }
                        errors.push(format!("{entry_name}: exceeds 25 MB limit"));
                        continue;
                    }
                    Err(err) => {
                        errors.push(format!("{entry_name}: {err}"));
                        continue;
                    }
                }
            }
        } else if is_supported_resume_ext(path) {
            let staging_dir = match direct_staging_dir {
                Some(ref dir) => dir.clone(),
                None => match resolve_staging_root().and_then(|d| {
                    let batch = d.join(Uuid::new_v4().to_string());
                    fs::create_dir_all(&batch)?;
                    Ok(batch)
                }) {
                    Ok(dir) => {
                        direct_staging_dir = Some(dir.clone());
                        dir
                    }
                    Err(err) => {
                        errors.push(format!("{raw_path}: {err}"));
                        continue;
                    }
                },
            };
            let display_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("resume.pdf")
                .to_string();
            let safe_name = sanitize_resume_filename(&display_name, "resume.pdf");
            let target = staging_dir.join(format!("{}_{}", direct_index, safe_name));
            direct_index += 1;
            if let Err(err) = copy_file_to_staging_bounded(path, &target, MAX_ENTRY_BYTES) {
                let _ = fs::remove_file(&target);
                errors.push(format!("{raw_path}: {err}"));
                continue;
            }
            out.push((target, display_name));
        } else {
            errors.push(format!(
                "{raw_path}: unsupported file type (use PDF, DOCX, DOC, RTF, or ZIP)"
            ));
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
        if let Ok(canonical_staging) = staging_dir.canonicalize() {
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
        let temp_dir =
            std::env::temp_dir().join(format!("localats_staging_test_{}", Uuid::new_v4()));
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
        assert_ne!(staged[0].0, rtf_path);
        assert!(staged[0].0.exists());
        assert!(is_in_staging_dir(&staged[0].0));
        assert_eq!(staged[0].1, "candidate.rtf");
        assert_eq!(staged[1].1, "archived_resume.rtf");
        assert!(staged[1].0.exists());
        assert!(is_in_staging_dir(&staged[1].0));

        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("unsupported file type"));

        if let Ok(staging_dir) = get_resume_staging_dir() {
            let canonical_staging = staging_dir.canonicalize().unwrap_or(staging_dir);
            cleanup_staged_file_if_managed(&staged[0].0, &canonical_staging);
            cleanup_staged_file_if_managed(&staged[1].0, &canonical_staging);
        }
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_expand_inputs_sanitizes_zip_backslash_names() {
        let temp_dir =
            std::env::temp_dir().join(format!("localats_staging_bs_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();

        let zip_path = temp_dir.join("batch_bs.zip");
        {
            let zip_file = fs::File::create(&zip_path).unwrap();
            let mut writer = ZipWriter::new(zip_file);
            writer
                .start_file(
                    "..\\..\\evil folder\\traversal.pdf",
                    SimpleFileOptions::default(),
                )
                .unwrap();
            writer.write_all(b"%PDF-1.4 traversal").unwrap();
            writer
                .start_file("windows\\sub\\Jane Doe.pdf", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"%PDF-1.4 dummy").unwrap();
            writer.finish().unwrap();
        }

        let (staged, errors) =
            expand_inputs_to_staged_files(&[zip_path.to_string_lossy().to_string()]);
        assert!(errors.is_empty());
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].1, "Jane_Doe.pdf");
        assert!(is_in_staging_dir(&staged[0].0));

        if let Ok(staging_dir) = get_resume_staging_dir() {
            let canonical_staging = staging_dir.canonicalize().unwrap_or(staging_dir);
            cleanup_staged_file_if_managed(&staged[0].0, &canonical_staging);
        }
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_zip_without_supported_resumes_skips_staging_dir() {
        let temp_dir = tempfile::tempdir().unwrap();
        let staging_root = temp_dir.path().join("staging");
        let zip_path = temp_dir.path().join("empty_resumes.zip");
        {
            let zip_file = fs::File::create(&zip_path).unwrap();
            let mut writer = ZipWriter::new(zip_file);
            writer
                .start_file("readme.txt", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"not a resume").unwrap();
            writer.finish().unwrap();
        }

        let (staged, errors) = expand_inputs_to_staged_files_in(
            &[zip_path.to_string_lossy().to_string()],
            Some(&staging_root),
        );
        assert!(staged.is_empty());
        assert!(errors.is_empty());
        assert!(!staging_root.exists());
    }

    #[test]
    fn test_zip_caps_inspected_central_directory_entries() {
        let temp_dir = tempfile::tempdir().unwrap();
        let staging_root = temp_dir.path().join("staging");
        let zip_path = temp_dir.path().join("many_entries.zip");
        {
            let zip_file = fs::File::create(&zip_path).unwrap();
            let mut writer = ZipWriter::new(zip_file);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for i in 0..1005 {
                writer.start_file(format!("junk_{i}.txt"), opts).unwrap();
            }
            writer.start_file("late_resume.pdf", opts).unwrap();
            writer.write_all(b"%PDF-1.4 late").unwrap();
            writer.finish().unwrap();
        }

        let (staged, errors) = expand_inputs_to_staged_files_in(
            &[zip_path.to_string_lossy().to_string()],
            Some(&staging_root),
        );
        assert!(staged.is_empty());
        assert!(!staging_root.exists());
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("stopped after inspecting 1000 zip entries"));
    }

    #[cfg(unix)]
    #[test]
    fn test_copy_file_to_staging_refuses_symlink() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("real.pdf");
        let link = temp_dir.path().join("link.pdf");
        let dest = temp_dir.path().join("staged.pdf");
        fs::write(&target, b"%PDF-1.4 real").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let err = copy_file_to_staging_bounded(&link, &dest, 1024).unwrap_err();
        assert!(err.to_string().contains("symlink"), "unexpected err: {err}");
        assert!(!dest.exists());
    }

    #[test]
    fn test_stream_copy_bounded_uses_atomic_dotfile_and_cleans_up_oversize() {
        let temp_dir = tempfile::tempdir().unwrap();
        let dest = temp_dir.path().join("out.pdf");

        let too_large = [b'x'; 20];
        let res = stream_copy_bounded(&too_large[..], &dest, 10).unwrap();
        assert!(res.is_none());
        assert!(!dest.exists());
        let leftovers: Vec<_> = fs::read_dir(temp_dir.path()).unwrap().collect();
        assert!(leftovers.is_empty(), "temp dotfile should be cleaned up");

        let ok_data = b"small";
        let res = stream_copy_bounded(&ok_data[..], &dest, 10).unwrap();
        assert_eq!(res, Some(5));
        assert_eq!(fs::read(&dest).unwrap(), ok_data);
        let entries: Vec<_> = fs::read_dir(temp_dir.path()).unwrap().collect();
        assert_eq!(entries.len(), 1);
    }
}
