mod doc;
mod doc_convert;
mod docx;
mod ocr;
mod pdf;
mod process;
mod quality;

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};

pub(super) const MAX_EXTRACT_FILE_BYTES: u64 = 25 * 1024 * 1024;
pub(super) const MAX_EXTRACTED_TEXT_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn validate_regular_file_size(path: &Path, max_bytes: u64) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("Failed to stat resume file: {:?}", path))?;
    if meta.file_type().is_symlink() {
        anyhow::bail!("Refusing to access symlink: {:?}", path);
    }
    if !meta.file_type().is_file() {
        anyhow::bail!("Refusing to access non-regular file: {:?}", path);
    }
    if meta.len() > max_bytes {
        anyhow::bail!("File exceeds {} byte limit: {:?}", max_bytes, path);
    }
    Ok(meta)
}

pub(super) fn read_file_to_string_bounded(path: &Path, max_bytes: u64) -> Result<String> {
    validate_regular_file_size(path, max_bytes)?;
    let file = fs::File::open(path).with_context(|| format!("Failed to open file: {:?}", path))?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("Failed to read file: {:?}", path))?;
    if bytes.len() as u64 > max_bytes {
        anyhow::bail!("File exceeds {} byte limit: {:?}", max_bytes, path);
    }
    String::from_utf8(bytes).with_context(|| format!("File is not valid UTF-8: {:?}", path))
}

pub(super) fn copy_regular_file_bounded(src: &Path, dst: &Path, max_bytes: u64) -> Result<()> {
    validate_regular_file_size(src, max_bytes)?;
    let mut reader = fs::File::open(src)
        .with_context(|| format!("Failed to open source file: {:?}", src))?
        .take(max_bytes.saturating_add(1));
    let mut writer = fs::File::create(dst)
        .with_context(|| format!("Failed to create destination file: {:?}", dst))?;
    let copied = std::io::copy(&mut reader, &mut writer)
        .with_context(|| format!("Failed to copy {:?} to {:?}", src, dst))?;
    if copied > max_bytes {
        drop(writer);
        let _ = fs::remove_file(dst);
        anyhow::bail!("File exceeds {} byte limit: {:?}", max_bytes, src);
    }
    writer
        .flush()
        .with_context(|| format!("Failed to flush destination file: {:?}", dst))?;
    Ok(())
}

pub(super) fn atomic_copy_regular_file_bounded(
    src: &Path,
    dst: &Path,
    max_bytes: u64,
) -> Result<()> {
    let parent = dst
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = dst.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));
    if let Err(err) = copy_regular_file_bounded(src, &tmp_path, max_bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, dst) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err).with_context(|| format!("Failed to rename {:?} to {:?}", tmp_path, dst));
    }
    Ok(())
}

use super::{strip_markdown, AuditFlag, OcrEngine};
use doc::DocKind;
use ocr::{
    ocr_page_cap_audit_flag, read_combined_txt_dir, run_indra_ocr, run_lit_batch_parse_dir,
    run_lit_ocr_with_audit, screenshot_pdf_pages,
};
use pdf::{extract_digital_pdf_text, finalize_pdf_with_digital_fallback};
use process::{find_cli_binary, run_command_with_timeout};
use quality::clean_extracted_text;

pub use doc::extract_text_from_doc;
pub(in crate::services::resume) use doc_convert::{
    normalize_doc_to_docx_path, normalize_docs_batch_to_dir, normalized_docx_display_name,
};
pub use docx::extract_text_from_docx;
pub(super) use ocr::run_ocr_fallback_with_audit;
pub use pdf::{
    extract_text_from_pdf, extract_text_from_pdf_with_method, extract_text_from_pdf_with_ocr,
};
pub(super) use quality::has_usable_resume_text;
pub use quality::is_text_quality_sufficient;

/// Unified resume text extractor supporting `.pdf`, `.docx`, and `.doc`.
pub fn extract_text_from_file(path: &Path) -> Result<String> {
    extract_text_from_file_with_ocr(path, OcrEngine::from_env())
}

/// Unified resume text extractor with an explicit OCR engine configuration.
pub fn extract_text_from_file_with_ocr(path: &Path, ocr: OcrEngine) -> Result<String> {
    extract_text_from_file_with_method(path, ocr).map(|(t, _)| t)
}

/// Unified resume text extractor returning `(text, parse_method)`.
pub fn extract_text_from_file_with_method(
    path: &Path,
    ocr: OcrEngine,
) -> Result<(String, &'static str)> {
    validate_regular_file_size(path, MAX_EXTRACT_FILE_BYTES)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "pdf" => extract_text_from_pdf_with_method(path, ocr),
        "docx" => extract_text_from_docx(path).map(|t| (t, "digital")),
        "doc" | "rtf" => extract_text_from_doc(path).map(|t| (t, "digital")),
        _ => {
            // Sniff magic bytes
            let mut buf = [0u8; 512];
            let n = fs::File::open(path)
                .and_then(|mut f| f.read(&mut buf))
                .unwrap_or(0);
            let header = &buf[..n];
            if header.starts_with(b"%PDF") {
                extract_text_from_pdf_with_method(path, ocr)
            } else {
                match doc::classify_doc_bytes(header) {
                    DocKind::DocxZip => extract_text_from_docx(path).map(|t| (t, "digital")),
                    DocKind::Html | DocKind::Ole2 | DocKind::Rtf => {
                        extract_text_from_doc(path).map(|t| (t, "digital"))
                    }
                    DocKind::Unknown => {
                        anyhow::bail!("Unsupported resume file format: {:?}", path)
                    }
                }
            }
        }
    }
}

fn is_pdf_file(path: &Path) -> bool {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        return true;
    }
    let mut header = [0u8; 4];
    if let Ok(mut f) = fs::File::open(path) {
        if f.read_exact(&mut header).is_ok() {
            return &header == b"%PDF";
        }
    }
    false
}

/// Batch resume text extractor that keeps `lit` or `indra-ocr` warm via a single
/// batch invocation across all PDFs needing OCR.
pub fn extract_texts_batch_with_method(
    paths: &[&Path],
    ocr: OcrEngine,
) -> Vec<Result<(String, &'static str)>> {
    extract_texts_batch_with_audit(paths, ocr)
        .into_iter()
        .map(|res| res.map(|(text, method, _)| (text, method)))
        .collect()
}

type ExtractedAuditResult = Result<(String, &'static str, Vec<AuditFlag>)>;

pub(super) fn extract_texts_batch_with_audit(
    paths: &[&Path],
    ocr: OcrEngine,
) -> Vec<ExtractedAuditResult> {
    struct PendingPdf<'a> {
        idx: usize,
        path: &'a Path,
        digital_text: String,
        digital_err: Option<anyhow::Error>,
    }

    struct PendingDoc<'a> {
        idx: usize,
        path: &'a Path,
        kind: DocKind,
    }

    let lit_backend = match ocr {
        OcrEngine::OcriaNano => Some("ocria-nano"),
        OcrEngine::Tesseract => Some("tesseract"),
        OcrEngine::Off | OcrEngine::IndraOcr => None,
    };
    let use_batch_ocr = ocr != OcrEngine::Off;

    let mut results: Vec<Option<ExtractedAuditResult>> = (0..paths.len()).map(|_| None).collect();
    let mut pending_pdfs: Vec<PendingPdf<'_>> = Vec::new();
    let mut pending_docs: Vec<PendingDoc<'_>> = Vec::new();

    for (idx, &path) in paths.iter().enumerate() {
        if let Err(err) = validate_regular_file_size(path, MAX_EXTRACT_FILE_BYTES) {
            results[idx] = Some(Err(err));
            continue;
        }
        if use_batch_ocr && is_pdf_file(path) {
            let (digital_text, digital_err) = extract_digital_pdf_text(path);
            if is_text_quality_sufficient(&strip_markdown(&digital_text)) {
                results[idx] = Some(Ok((digital_text, "digital", Vec::new())));
            } else {
                pending_pdfs.push(PendingPdf {
                    idx,
                    path,
                    digital_text,
                    digital_err,
                });
            }
        } else if let Ok(kind @ (DocKind::Ole2 | DocKind::Rtf)) = doc::sniff_doc_kind(path) {
            pending_docs.push(PendingDoc { idx, path, kind });
        } else {
            results[idx] = Some(
                extract_text_from_file_with_method(path, ocr).map(|(t, m)| (t, m, Vec::new())),
            );
        }
    }

    if !pending_docs.is_empty() {
        let pending_inputs: Vec<(&Path, DocKind)> =
            pending_docs.iter().map(|p| (p.path, p.kind)).collect();
        let converted = doc_convert::convert_docs_batch_to_docx(&pending_inputs);
        for (pending, converted_opt) in pending_docs.into_iter().zip(converted.paths) {
            results[pending.idx] = Some(
                doc::extract_text_from_doc_with_converted(
                    pending.path,
                    pending.kind,
                    converted_opt.as_deref(),
                )
                .map(|t| (t, "digital", Vec::new())),
            );
        }
    }

    if !pending_pdfs.is_empty() {
        let mut batch_texts: Vec<Option<String>> = vec![None; pending_pdfs.len()];
        let mut batch_truncated: Vec<Option<usize>> = vec![None; pending_pdfs.len()];
        if let (Some(backend), Some(lit_bin)) = (lit_backend, find_cli_binary("lit")) {
            if let (Ok(in_tmp), Ok(out_tmp)) = (tempfile::tempdir(), tempfile::tempdir()) {
                let mut any_pages = false;
                for (b_idx, pending) in pending_pdfs.iter().enumerate() {
                    let sub_in = in_tmp.path().join(format!("doc_{b_idx}"));
                    if fs::create_dir_all(&sub_in).is_ok() {
                        let shot = screenshot_pdf_pages(&lit_bin, pending.path, &sub_in);
                        batch_truncated[b_idx] = shot.truncated_from;
                        if !shot.pages.is_empty() {
                            any_pages = true;
                        }
                    }
                }
                if any_pages
                    && run_lit_batch_parse_dir(
                        &lit_bin,
                        in_tmp.path(),
                        out_tmp.path(),
                        backend,
                        true,
                    )
                {
                    for (b_idx, slot) in batch_texts.iter_mut().enumerate() {
                        let sub_out = out_tmp.path().join(format!("doc_{b_idx}"));
                        *slot = read_combined_txt_dir(&sub_out);
                    }
                }
            }
        } else if ocr == OcrEngine::IndraOcr {
            if let Some(indra_bin) = find_cli_binary("indra-ocr") {
                if let (Ok(in_tmp), Ok(out_tmp)) = (tempfile::tempdir(), tempfile::tempdir()) {
                    let mut staged_inputs: Vec<PathBuf> = Vec::with_capacity(pending_pdfs.len());
                    for (b_idx, pending) in pending_pdfs.iter().enumerate() {
                        let staged = in_tmp.path().join(format!("doc_{b_idx}.pdf"));
                        if atomic_copy_regular_file_bounded(
                            pending.path,
                            &staged,
                            MAX_EXTRACT_FILE_BYTES,
                        )
                        .is_ok()
                        {
                            staged_inputs.push(staged);
                        }
                    }
                    if !staged_inputs.is_empty() {
                        let mut indra_cmd = std::process::Command::new(&indra_bin);
                        indra_cmd
                            .args(&staged_inputs)
                            .arg("--out")
                            .arg(out_tmp.path())
                            .arg("--format")
                            .arg("md")
                            .arg("--mode")
                            .arg("ocr")
                            .arg("--keep-furniture");
                        let output =
                            run_command_with_timeout(&mut indra_cmd, Duration::from_secs(300));
                        if output.map(|o| o.status.success()).unwrap_or(false) {
                            for (b_idx, slot) in batch_texts.iter_mut().enumerate() {
                                let md_path = out_tmp.path().join(format!("doc_{b_idx}.md"));
                                if let Ok(raw) =
                                    read_file_to_string_bounded(&md_path, MAX_EXTRACTED_TEXT_BYTES)
                                {
                                    let cleaned = clean_extracted_text(&raw);
                                    if !cleaned.trim().is_empty() {
                                        *slot = Some(cleaned);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let primary_label = match ocr {
            OcrEngine::IndraOcr => "indra-ocr",
            OcrEngine::Tesseract => "tesseract",
            OcrEngine::OcriaNano | OcrEngine::Off => "ocria-nano",
        };
        for ((pending, batch_txt), truncated_from) in pending_pdfs
            .into_iter()
            .zip(batch_texts)
            .zip(batch_truncated)
        {
            let mut flags = Vec::new();
            let ocr_result = match batch_txt {
                Some(t) => {
                    if let Some(total) = truncated_from {
                        flags.push(ocr_page_cap_audit_flag(total));
                    }
                    Some((t, primary_label))
                }
                None => match ocr {
                    OcrEngine::IndraOcr => {
                        run_lit_ocr_with_audit(pending.path, "ocria-nano").map(|(t, f)| {
                            flags.extend(f);
                            (t, "ocria-nano")
                        })
                    }
                    _ => run_indra_ocr(pending.path).map(|t| (t, "indra-ocr")),
                },
            };
            results[pending.idx] = Some(
                finalize_pdf_with_digital_fallback(
                    ocr_result,
                    pending.digital_text,
                    pending.digital_err,
                )
                .map(|(t, m)| (t, m, flags)),
            );
        }
    }

    results
        .into_iter()
        .map(|r| r.unwrap_or_else(|| Err(anyhow::anyhow!("Missing extraction result"))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::docx::extract_text_from_word_xml;
    use crate::services::resume::strip_markdown;

    #[test]
    fn word_xml_headings_emphasis_and_lists_emit_clean_markdown() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="Title"/></w:pPr>
      <w:r><w:t>Jane Doe</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading 1"/></w:pPr>
      <w:r><w:t>   </w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="heading 2"/></w:pPr>
      <w:r><w:t>Experience</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading3"/><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr>
      <w:r><w:t>Acme Corp</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:rPr><w:b/></w:rPr><w:t>Senior </w:t></w:r>
      <w:r><w:rPr><w:b w:val="1"/></w:rPr><w:t>Engineer </w:t></w:r>
      <w:r><w:rPr><w:b w:val="0"/><w:i/></w:rPr><w:t>2020-2024</w:t></w:r>
      <w:r><w:rPr><w:b/><w:i w:val="false"/></w:rPr><w:t>   </w:t></w:r>
      <w:r><w:t>Remote</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr>
      <w:r><w:t>Built </w:t></w:r>
      <w:r><w:rPr><w:b/><w:i/></w:rPr><w:t>Rust</w:t></w:r>
      <w:r><w:t> APIs</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr>
      <w:r><w:t>Scaled FTS5 search</w:t></w:r>
    </w:p>
    <w:p><w:r><w:t>Summary paragraph</w:t></w:r></w:p>
  </w:body>
</w:document>"#;

        let md = extract_text_from_word_xml(xml).unwrap();
        assert_eq!(
            md,
            "# Jane Doe\n\n## Experience\n\n### Acme Corp\n**Senior Engineer** *2020-2024*   Remote\n- Built ***Rust*** APIs\n- Scaled FTS5 search\n\nSummary paragraph"
        );
        assert!(!md.contains("****"));
        assert!(!md.contains("** **"));

        let stripped = strip_markdown(&md);
        assert_eq!(
            stripped,
            "Jane Doe\nExperience\nAcme Corp\nSenior Engineer 2020-2024   Remote\nBuilt Rust APIs\nScaled FTS5 search\nSummary paragraph"
        );
    }

    #[test]
    fn word_xml_tables_emit_gfm_and_join_multiparagraph_cells() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Education</w:t></w:r></w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Degree</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Details</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>B.Tech | CS</w:t></w:r></w:p></w:tc>
        <w:tc>
          <w:p><w:r><w:t>IIT Delhi</w:t></w:r></w:p>
          <w:p><w:r><w:t>2016 - 2020</w:t></w:r></w:p>
        </w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p/></w:tc>
        <w:tc><w:p/></w:tc>
      </w:tr>
    </w:tbl>
    <w:p><w:r><w:t>End</w:t></w:r></w:p>
  </w:body>
</w:document>"#;

        let md = extract_text_from_word_xml(xml).unwrap();
        assert_eq!(
            md,
            "## Education\n\n| **Degree** | **Details** |\n|---|---|\n| B.Tech \\| CS | IIT Delhi 2016 - 2020 |\n\nEnd"
        );
        let stripped = strip_markdown(&md);
        assert_eq!(
            stripped,
            "Education\nDegree Details\nB.Tech | CS IIT Delhi 2016 - 2020\nEnd"
        );
    }

    #[test]
    fn extensionless_magic_byte_sniffing() {
        use super::{extract_text_from_file_with_method, OcrEngine};
        use std::io::Write;

        let dir = std::env::temp_dir();
        let pid = std::process::id();

        // 1. PK\x03\x04 (DOCX without extension)
        let docx_path = dir.join(format!("localats_sniff_docx_{pid}"));
        {
            let file = std::fs::File::create(&docx_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("word/document.xml", options).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>Extensionless DOCX</w:t></w:r></w:p></w:body>
</w:document>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }
        let (text, method) =
            extract_text_from_file_with_method(&docx_path, OcrEngine::Off).unwrap();
        let _ = std::fs::remove_file(&docx_path);
        assert_eq!(method, "digital");
        assert!(text.contains("Extensionless DOCX"));

        // 2. HTML without extension
        let html_path = dir.join(format!("localats_sniff_html_{pid}"));
        std::fs::write(
            &html_path,
            b"<html><body><h1>Extensionless HTML</h1></body></html>",
        )
        .unwrap();
        let (text, method) =
            extract_text_from_file_with_method(&html_path, OcrEngine::Off).unwrap();
        let _ = std::fs::remove_file(&html_path);
        assert_eq!(method, "digital");
        assert!(text.contains("# Extensionless HTML"));

        // 3. {\rtf1...} without extension (routed to RTF extractor, not rejected as Unknown)
        let rtf_path = dir.join(format!("localats_sniff_rtf_{pid}"));
        std::fs::write(&rtf_path, br"{\rtf1\ansi Hello RTF}").unwrap();
        let rtf_res = extract_text_from_file_with_method(&rtf_path, OcrEngine::Off);
        let _ = std::fs::remove_file(&rtf_path);
        if let Err(err) = rtf_res {
            assert!(
                !err.to_string().contains("Unsupported resume file format"),
                "RTF should not be classified as Unknown: {err}"
            );
        }

        // 4. Unknown without extension bails
        let unk_path = dir.join(format!("localats_sniff_unk_{pid}"));
        std::fs::write(&unk_path, b"not a known resume format \x00\x01\x02").unwrap();
        let err = extract_text_from_file_with_method(&unk_path, OcrEngine::Off).unwrap_err();
        let _ = std::fs::remove_file(&unk_path);
        assert!(err.to_string().contains("Unsupported resume file format"));
    }

    #[test]
    fn extract_texts_batch_with_method_handles_html_disguised_doc() {
        use super::{extract_texts_batch_with_method, OcrEngine};

        let dir = std::env::temp_dir();
        let path = dir.join(format!("localats_batch_html_{}.doc", std::process::id()));
        std::fs::write(
            &path,
            b"<html><body><h1>Batch Candidate</h1><p>Rust Developer</p></body></html>",
        )
        .unwrap();

        let results = extract_texts_batch_with_method(&[path.as_path()], OcrEngine::Off);
        let _ = std::fs::remove_file(&path);
        assert_eq!(results.len(), 1);
        let (text, method) = results.into_iter().next().unwrap().unwrap();
        assert_eq!(method, "digital");
        assert!(text.contains("# Batch Candidate"));
        assert!(text.contains("Rust Developer"));
    }

    #[cfg(unix)]
    #[test]
    fn extract_text_from_file_rejects_symlink_dir_and_oversized_file() {
        use super::{extract_text_from_file_with_method, OcrEngine, MAX_EXTRACT_FILE_BYTES};

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("resume.html");
        std::fs::write(&target, b"<html><body>Jane</body></html>").unwrap();
        let link = dir.path().join("resume_link.html");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let err = extract_text_from_file_with_method(&link, OcrEngine::Off).unwrap_err();
        assert!(
            err.to_string().contains("symlink"),
            "unexpected error: {err}"
        );

        let err = extract_text_from_file_with_method(dir.path(), OcrEngine::Off).unwrap_err();
        assert!(
            err.to_string().contains("non-regular"),
            "unexpected error: {err}"
        );

        let big = dir.path().join("huge.doc");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_EXTRACT_FILE_BYTES + 1).unwrap();
        drop(f);
        let err = extract_text_from_file_with_method(&big, OcrEngine::Off).unwrap_err();
        assert!(err.to_string().contains("limit"), "unexpected error: {err}");
    }
}
