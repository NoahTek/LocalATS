use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::process::{find_cli_binary, run_command_with_timeout};
use super::quality::clean_extracted_text;
use super::{
    atomic_copy_regular_file_bounded, read_file_to_string_bounded, validate_regular_file_size,
    MAX_EXTRACTED_TEXT_BYTES,
};
use crate::services::resume::{AuditFlag, AuditSeverity, OcrEngine};

pub(super) const MAX_OCR_PDF_PAGES: usize = 8;
const MAX_OCR_INPUT_BYTES: u64 = 25 * 1024 * 1024;

pub(super) struct ScreenshotOutcome {
    pub pages: Vec<PathBuf>,
    pub truncated_from: Option<usize>,
}

pub(super) fn ocr_page_cap_audit_flag(total_pages: usize) -> AuditFlag {
    AuditFlag {
        code: "ocr_page_limit".to_string(),
        field: "raw_text".to_string(),
        severity: AuditSeverity::Warning,
        message: format!(
            "PDF had {} pages; OCR was capped at the first {} pages",
            total_pages, MAX_OCR_PDF_PAGES
        ),
    }
}

fn collect_sorted_files_with_ext(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().and_then(|s| s.to_str()) == Some(ext)
                && fs::symlink_metadata(p)
                    .map(|m| m.file_type().is_file())
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    files
}

fn pdf_page_count(path: &Path) -> Option<usize> {
    let oxide_count = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pdf_oxide::PdfDocument::open(path)
            .ok()
            .and_then(|doc| doc.page_count().ok())
    }))
    .ok()
    .flatten();
    if oxide_count.is_some() {
        return oxide_count;
    }

    let pdfinfo_bin = find_cli_binary("pdfinfo")?;
    let mut cmd = std::process::Command::new(pdfinfo_bin);
    cmd.arg("--").arg(path);
    let out = run_command_with_timeout(&mut cmd, Duration::from_secs(10)).ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout.lines().find_map(|line| {
        let rest = line.strip_prefix("Pages:")?;
        rest.trim().parse::<usize>().ok()
    })
}

pub(super) fn screenshot_pdf_pages(
    lit_bin: &Path,
    path: &Path,
    out_dir: &Path,
) -> ScreenshotOutcome {
    if validate_regular_file_size(path, MAX_OCR_INPUT_BYTES).is_err() {
        return ScreenshotOutcome {
            pages: Vec::new(),
            truncated_from: None,
        };
    }
    let known_pages = pdf_page_count(path);
    if known_pages == Some(0) {
        return ScreenshotOutcome {
            pages: Vec::new(),
            truncated_from: None,
        };
    }
    let pre_truncated_from = known_pages.filter(|&n| n > MAX_OCR_PDF_PAGES);

    let mut shot_cmd = std::process::Command::new(lit_bin);
    shot_cmd
        .arg("screenshot")
        .arg("-o")
        .arg(out_dir)
        .arg("--dpi")
        .arg("250")
        .arg("-q");
    if let Some(total_pages) = pre_truncated_from {
        tracing::warn!(
            path = %path.display(),
            total_pages,
            max_pages = MAX_OCR_PDF_PAGES,
            "PDF exceeds OCR page limit; capping pages"
        );
        shot_cmd
            .arg("--target-pages")
            .arg(format!("1-{MAX_OCR_PDF_PAGES}"));
    }
    shot_cmd.arg("--").arg(path);
    let Ok(shot_out) = run_command_with_timeout(&mut shot_cmd, Duration::from_secs(60)) else {
        return ScreenshotOutcome {
            pages: Vec::new(),
            truncated_from: None,
        };
    };
    if !shot_out.status.success() {
        return ScreenshotOutcome {
            pages: Vec::new(),
            truncated_from: None,
        };
    }

    let mut pages = collect_sorted_files_with_ext(out_dir, "png");
    let total_pages = pages.len();
    let truncated_from = if total_pages > MAX_OCR_PDF_PAGES {
        tracing::warn!(
            path = %path.display(),
            total_pages,
            max_pages = MAX_OCR_PDF_PAGES,
            "PDF exceeds OCR page limit; capping pages"
        );
        for extra in pages.drain(MAX_OCR_PDF_PAGES..) {
            let _ = fs::remove_file(extra);
        }
        Some(total_pages)
    } else {
        pre_truncated_from
    };
    ScreenshotOutcome {
        pages,
        truncated_from,
    }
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
        .arg("--format")
        .arg("markdown")
        .arg("--ocr-backend")
        .arg(backend)
        .arg("-q");
    if recursive {
        cmd.arg("--recursive");
    }
    cmd.arg("--").arg(in_dir).arg(out_dir);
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
        let remaining = (MAX_EXTRACTED_TEXT_BYTES as usize).saturating_sub(combined.len());
        if remaining == 0 {
            break;
        }
        if let Ok(page_txt) = read_file_to_string_bounded(&p, remaining as u64) {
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

pub(super) fn run_lit_ocr_with_audit(
    path: &Path,
    backend: &str,
) -> Option<(String, Vec<AuditFlag>)> {
    validate_regular_file_size(path, MAX_OCR_INPUT_BYTES).ok()?;
    let lit_bin = find_cli_binary("lit")?;
    let in_tmp = tempfile::tempdir().ok()?;
    let out_tmp = tempfile::tempdir().ok()?;
    let shot = screenshot_pdf_pages(&lit_bin, path, in_tmp.path());
    if shot.pages.is_empty() {
        return None;
    }
    if !run_lit_batch_parse_dir(&lit_bin, in_tmp.path(), out_tmp.path(), backend, false) {
        return None;
    }
    let text = read_combined_txt_dir(out_tmp.path())?;
    let flags = shot
        .truncated_from
        .map(ocr_page_cap_audit_flag)
        .into_iter()
        .collect();
    Some((text, flags))
}

pub(super) fn run_indra_ocr(path: &Path) -> Option<String> {
    validate_regular_file_size(path, MAX_OCR_INPUT_BYTES).ok()?;
    let indra_bin = find_cli_binary("indra-ocr")?;
    let in_tmp = tempfile::tempdir().ok()?;
    let staged = in_tmp.path().join("input.pdf");
    atomic_copy_regular_file_bounded(path, &staged, MAX_OCR_INPUT_BYTES).ok()?;
    let mut indra_cmd = std::process::Command::new(&indra_bin);
    indra_cmd
        .arg("--format")
        .arg("md")
        .arg("--mode")
        .arg("ocr")
        .arg("--keep-furniture")
        .arg("--")
        .arg(&staged);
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

pub(in crate::services::resume) fn run_ocr_fallback_with_audit(
    path: &Path,
    engine: OcrEngine,
) -> Option<(String, &'static str, Vec<AuditFlag>)> {
    match engine {
        OcrEngine::Off => None,
        OcrEngine::OcriaNano => run_lit_ocr_with_audit(path, "ocria-nano")
            .map(|(t, flags)| (t, "ocria-nano", flags))
            .or_else(|| run_indra_ocr(path).map(|t| (t, "indra-ocr", Vec::new()))),
        OcrEngine::Tesseract => run_lit_ocr_with_audit(path, "tesseract")
            .map(|(t, flags)| (t, "tesseract", flags))
            .or_else(|| run_indra_ocr(path).map(|t| (t, "indra-ocr", Vec::new()))),
        OcrEngine::IndraOcr => run_indra_ocr(path)
            .map(|t| (t, "indra-ocr", Vec::new()))
            .or_else(|| {
                run_lit_ocr_with_audit(path, "ocria-nano")
                    .map(|(t, flags)| (t, "ocria-nano", flags))
            }),
    }
}

pub(in crate::services::resume) fn run_ocr_fallback_with_method(
    path: &Path,
    engine: OcrEngine,
) -> Option<(String, &'static str)> {
    run_ocr_fallback_with_audit(path, engine).map(|(t, m, _)| (t, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_indra_ocr_rejects_oversized_input() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("huge.pdf");
        let file = fs::File::create(&big).unwrap();
        file.set_len(MAX_OCR_INPUT_BYTES + 1).unwrap();
        drop(file);
        assert!(run_indra_ocr(&big).is_none());
        assert!(run_indra_ocr(dir.path()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn ocr_rejects_symlinks_and_oversized_text_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.md");
        fs::write(&target, "real content").unwrap();
        let link = dir.path().join("link.md");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let files = collect_sorted_files_with_ext(dir.path(), "md");
        assert_eq!(files, vec![target]);

        assert!(run_indra_ocr(&link).is_none());

        let big_dir = tempfile::tempdir().unwrap();
        let big_md = big_dir.path().join("huge.md");
        let f = fs::File::create(&big_md).unwrap();
        f.set_len(MAX_EXTRACTED_TEXT_BYTES + 1).unwrap();
        drop(f);
        assert!(read_combined_txt_dir(big_dir.path()).is_none());
    }

    #[test]
    fn pdf_page_count_reads_minimal_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("two_pages.pdf");
        let bytes = b"%PDF-1.4\n\
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >> endobj\n\
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >> endobj\n\
4 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >> endobj\n\
xref\n0 5\n\
0000000000 65535 f \n\
0000000009 00000 n \n\
0000000058 00000 n \n\
0000000121 00000 n \n\
0000000190 00000 n \n\
trailer << /Size 5 /Root 1 0 R >>\n\
startxref\n259\n%%EOF\n";
        fs::write(&pdf, bytes).unwrap();
        assert_eq!(pdf_page_count(&pdf), Some(2));
    }
}
