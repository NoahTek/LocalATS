use std::fs;
use std::path::{Path, PathBuf};

use super::quality::clean_extracted_text;
use crate::services::resume::OcrEngine;

pub(super) fn find_cli_binary(name: &str) -> Option<PathBuf> {
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let exe_name = if !exe_suffix.is_empty() && !name.ends_with(exe_suffix) {
        Some(format!("{name}{exe_suffix}"))
    } else {
        None
    };

    let find_in_dir = |dir: &Path| -> Option<PathBuf> {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
        if let Some(ref exe) = exe_name {
            let exe_cand = dir.join(exe);
            if exe_cand.is_file() {
                return Some(exe_cand);
            }
        }
        None
    };

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if let Some(found) = find_in_dir(&dir) {
                return Some(found);
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        let local_bin = home.join(".local").join("bin");
        if let Some(found) = find_in_dir(&local_bin) {
            return Some(found);
        }
    }
    None
}

pub(super) fn no_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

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
    let Ok(shot_status) = no_window(&mut shot_cmd)
        .arg("screenshot")
        .arg(path)
        .arg("-o")
        .arg(out_dir)
        .arg("--dpi")
        .arg("250")
        .arg("-q")
        .status()
    else {
        return Vec::new();
    };
    if !shot_status.success() {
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
    let cmd = no_window(&mut cmd)
        .arg("batch-parse")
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
    cmd.status().map(|s| s.success()).unwrap_or(false)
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
    let out = no_window(&mut indra_cmd)
        .arg(path)
        .arg("--format")
        .arg("md")
        .arg("--mode")
        .arg("ocr")
        .arg("--keep-furniture")
        .output()
        .ok()?;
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
