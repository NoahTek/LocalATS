use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::process::{find_cli_binary, run_command_with_timeout};
use super::quality::clean_extracted_text;
use crate::services::resume::OcrEngine;

fn collect_sorted_files_with_ext(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some(ext))
        .collect();
    files.sort();
    files
}

pub(super) fn screenshot_pdf_pages(lit_bin: &Path, path: &Path, out_dir: &Path) -> Vec<PathBuf> {
    let mut shot_cmd = std::process::Command::new(lit_bin);
    shot_cmd
        .arg("screenshot")
        .arg(path)
        .arg("-o")
        .arg(out_dir)
        .arg("--dpi")
        .arg("250")
        .arg("-q");
    let Ok(shot_out) = run_command_with_timeout(&mut shot_cmd, Duration::from_secs(60)) else {
        return Vec::new();
    };
    if !shot_out.status.success() {
        return Vec::new();
    }

    let mut pages = collect_sorted_files_with_ext(out_dir, "png");
    if pages.len() > 8 {
        for extra in pages.drain(8..) {
            let _ = fs::remove_file(extra);
        }
    }
    pages
}

pub(super) fn run_lit_batch_parse_dir(
    lit_bin: &Path,
    in_dir: &Path,
    out_dir: &Path,
    backend: &str,
    recursive: bool,
) -> bool {
    let mut cmd = std::process::Command::new(lit_bin);
    cmd.arg("batch-parse")
        .arg(in_dir)
        .arg(out_dir)
        .arg("--format")
        .arg("markdown")
        .arg("--ocr-backend")
        .arg(backend)
        .arg("-q");
    if recursive {
        cmd.arg("--recursive");
    }
    let timeout = Duration::from_secs(if recursive { 300 } else { 180 });
    run_command_with_timeout(&mut cmd, timeout)
        .map(|out| out.status.success())
        .unwrap_or(false)
}

pub(super) fn read_combined_txt_dir(dir: &Path) -> Option<String> {
    let mut files = collect_sorted_files_with_ext(dir, "md");
    if files.is_empty() {
        files = collect_sorted_files_with_ext(dir, "txt");
    }
    if files.is_empty() {
        return None;
    }
    let mut combined = String::new();
    for p in files {
        if let Ok(page_txt) = fs::read_to_string(&p) {
            if !page_txt.trim().is_empty() {
                if !combined.is_empty() {
                    combined.push('\n');
                }
                combined.push_str(&page_txt);
            }
        }
    }
    let cleaned = clean_extracted_text(&combined);
    if cleaned.trim().is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

pub(super) fn run_lit_ocr(path: &Path, backend: &str) -> Option<String> {
    let lit_bin = find_cli_binary("lit")?;
    let in_tmp = tempfile::tempdir().ok()?;
    let out_tmp = tempfile::tempdir().ok()?;
    if screenshot_pdf_pages(&lit_bin, path, in_tmp.path()).is_empty() {
        return None;
    }
    if !run_lit_batch_parse_dir(&lit_bin, in_tmp.path(), out_tmp.path(), backend, false) {
        return None;
    }
    read_combined_txt_dir(out_tmp.path())
}

pub(super) fn run_indra_ocr(path: &Path) -> Option<String> {
    let indra_bin = find_cli_binary("indra-ocr")?;
    let mut indra_cmd = std::process::Command::new(&indra_bin);
    indra_cmd
        .arg(path)
        .arg("--format")
        .arg("md")
        .arg("--mode")
        .arg("ocr")
        .arg("--keep-furniture");
    let out = run_command_with_timeout(&mut indra_cmd, Duration::from_secs(60)).ok()?;
    if !out.status.success() {
        return None;
    }
    let cleaned = clean_extracted_text(&String::from_utf8_lossy(&out.stdout));
    if cleaned.trim().is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

pub(in crate::services::resume) fn run_ocr_fallback_with_method(
    path: &Path,
    engine: OcrEngine,
) -> Option<(String, &'static str)> {
    match engine {
        OcrEngine::Off => None,
        OcrEngine::OcriaNano => run_lit_ocr(path, "ocria-nano")
            .map(|t| (t, "ocria-nano"))
            .or_else(|| run_indra_ocr(path).map(|t| (t, "indra-ocr"))),
        OcrEngine::Tesseract => run_lit_ocr(path, "tesseract")
            .map(|t| (t, "tesseract"))
            .or_else(|| run_indra_ocr(path).map(|t| (t, "indra-ocr"))),
        OcrEngine::IndraOcr => run_indra_ocr(path)
            .map(|t| (t, "indra-ocr"))
            .or_else(|| run_lit_ocr(path, "ocria-nano").map(|t| (t, "ocria-nano"))),
    }
}
