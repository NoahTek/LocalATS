mod doc;
mod docx;
mod ocr;
mod pdf;
mod quality;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::{strip_markdown, OcrEngine};
use doc::looks_like_html;
use ocr::{
    find_cli_binary, no_window, read_combined_txt_dir, run_indra_ocr, run_lit_batch_parse_dir,
    run_lit_ocr, screenshot_pdf_pages,
};
use pdf::{extract_digital_pdf_text, finalize_pdf_with_digital_fallback};
use quality::clean_extracted_text;

pub use doc::extract_text_from_doc;
pub use docx::extract_text_from_docx;
pub(super) use ocr::run_ocr_fallback_with_method;
pub use pdf::{
    extract_text_from_pdf, extract_text_from_pdf_with_method, extract_text_from_pdf_with_ocr,
};
pub use quality::is_text_quality_sufficient;
pub(super) use quality::has_usable_resume_text;

/// Unified resume text extractor supporting `.pdf`, `.docx`, and `.doc`.
pub fn extract_text_from_file(path: &Path) -> Result<String> {
    extract_text_from_file_with_ocr(path, OcrEngine::from_env())
}

/// Unified resume text extractor with an explicit OCR engine configuration.
pub fn extract_text_from_file_with_ocr(path: &Path, ocr: OcrEngine) -> Result<String> {
    extract_text_from_file_with_method(path, ocr).map(|(t, _)| t)
}

/// Unified resume text extractor returning `(text, parse_method)`.
pub fn extract_text_from_file_with_method(path: &Path, ocr: OcrEngine) -> Result<(String, &'static str)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "pdf" => extract_text_from_pdf_with_method(path, ocr),
        "docx" => extract_text_from_docx(path).map(|t| (t, "digital")),
        "doc" => extract_text_from_doc(path).map(|t| (t, "digital")),
        _ => {
            // Sniff magic bytes
            let mut header = [0u8; 8];
            if let Ok(mut f) = fs::File::open(path) {
                let _ = f.read(&mut header);
            }
            if header.starts_with(b"%PDF") {
                extract_text_from_pdf_with_method(path, ocr)
            } else if header.starts_with(b"PK\x03\x04") {
                extract_text_from_docx(path).map(|t| (t, "digital"))
            } else if header.starts_with(b"\xD0\xCF\x11\xE0") || looks_like_html(&header) {
                extract_text_from_doc(path).map(|t| (t, "digital"))
            } else {
                anyhow::bail!("Unsupported resume file format: {:?}", path)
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
    struct PendingPdf<'a> {
        idx: usize,
        path: &'a Path,
        digital_text: String,
        digital_err: Option<anyhow::Error>,
    }

    let lit_backend = match ocr {
        OcrEngine::OcriaNano => Some("ocria-nano"),
        OcrEngine::Tesseract => Some("tesseract"),
        OcrEngine::Off | OcrEngine::IndraOcr => None,
    };
    let use_batch_ocr = ocr != OcrEngine::Off;

    let mut results: Vec<Option<Result<(String, &'static str)>>> =
        (0..paths.len()).map(|_| None).collect();
    let mut pending_pdfs: Vec<PendingPdf<'_>> = Vec::new();

    for (idx, &path) in paths.iter().enumerate() {
        if use_batch_ocr && is_pdf_file(path) {
            let (digital_text, digital_err) = extract_digital_pdf_text(path);
            if is_text_quality_sufficient(&strip_markdown(&digital_text)) {
                results[idx] = Some(Ok((digital_text, "digital")));
            } else {
                pending_pdfs.push(PendingPdf {
                    idx,
                    path,
                    digital_text,
                    digital_err,
                });
            }
        } else {
            results[idx] = Some(extract_text_from_file_with_method(path, ocr));
        }
    }

    if !pending_pdfs.is_empty() {
        let mut batch_texts: Vec<Option<String>> = vec![None; pending_pdfs.len()];
        if let (Some(backend), Some(lit_bin)) = (lit_backend, find_cli_binary("lit")) {
            if let (Ok(in_tmp), Ok(out_tmp)) = (tempfile::tempdir(), tempfile::tempdir()) {
                let mut any_pages = false;
                for (b_idx, pending) in pending_pdfs.iter().enumerate() {
                    let sub_in = in_tmp.path().join(format!("doc_{b_idx}"));
                    if fs::create_dir_all(&sub_in).is_ok()
                        && !screenshot_pdf_pages(&lit_bin, pending.path, &sub_in).is_empty()
                    {
                        any_pages = true;
                    }
                }
                if any_pages
                    && run_lit_batch_parse_dir(&lit_bin, in_tmp.path(), out_tmp.path(), backend, true)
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
                        if fs::copy(pending.path, &staged).is_ok() {
                            staged_inputs.push(staged);
                        }
                    }
                    if !staged_inputs.is_empty() {
                        let mut indra_cmd = std::process::Command::new(&indra_bin);
                        let status = no_window(&mut indra_cmd)
                            .args(&staged_inputs)
                            .arg("--out")
                            .arg(out_tmp.path())
                            .arg("--format")
                            .arg("md")
                            .arg("--mode")
                            .arg("ocr")
                            .arg("--keep-furniture")
                            .status();
                        if status.map(|s| s.success()).unwrap_or(false) {
                            for (b_idx, slot) in batch_texts.iter_mut().enumerate() {
                                let md_path = out_tmp.path().join(format!("doc_{b_idx}.md"));
                                if let Ok(raw) = fs::read_to_string(&md_path) {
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
        for (pending, batch_txt) in pending_pdfs.into_iter().zip(batch_texts) {
            let ocr_result = batch_txt
                .map(|t| (t, primary_label))
                .or_else(|| match ocr {
                    OcrEngine::IndraOcr => {
                        run_lit_ocr(pending.path, "ocria-nano").map(|t| (t, "ocria-nano"))
                    }
                    _ => run_indra_ocr(pending.path).map(|t| (t, "indra-ocr")),
                });
            results[pending.idx] = Some(finalize_pdf_with_digital_fallback(
                ocr_result,
                pending.digital_text,
                pending.digital_err,
            ));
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
}
