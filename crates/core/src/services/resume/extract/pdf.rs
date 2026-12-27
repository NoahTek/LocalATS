use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};

use super::ocr::run_ocr_fallback_with_method;
use super::process::{find_cli_binary, run_command_with_timeout};
use super::quality::{clean_extracted_text, is_text_quality_sufficient};
use crate::services::resume::{strip_markdown, OcrEngine};

fn extract_pdf_oxide_markdown(path: &Path) -> Result<String> {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<String> {
        let doc = pdf_oxide::PdfDocument::open(path)
            .with_context(|| format!("Failed to open PDF with pdf_oxide at {:?}", path))?;
        let opts = pdf_oxide::converters::ConversionOptions {
            reading_order_mode: pdf_oxide::converters::ReadingOrderMode::TopToBottomLeftToRight,
            ..Default::default()
        };
        doc.to_markdown_all(&opts).with_context(|| {
            format!(
                "Failed to convert PDF to markdown with pdf_oxide at {:?}",
                path
            )
        })
    }));

    match outcome {
        Ok(res) => res,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("unknown panic");
            anyhow::bail!("pdf_oxide panicked while extracting {:?}: {}", path, msg);
        }
    }
}

pub(super) fn extract_digital_pdf_text(path: &Path) -> (String, Option<anyhow::Error>) {
    let mut digital_text = String::new();
    let mut digital_err: Option<anyhow::Error> = None;

    match extract_pdf_oxide_markdown(path) {
        Ok(raw) => {
            let cleaned = clean_extracted_text(&raw);
            if !cleaned.trim().is_empty() {
                digital_text = cleaned;
            }
        }
        Err(e) => digital_err = Some(e),
    }

    if digital_text.is_empty() {
        if let Some(pdftotext_bin) = find_cli_binary("pdftotext") {
            let mut pdftotext_cmd = std::process::Command::new(pdftotext_bin);
            pdftotext_cmd.arg("-layout").arg("--").arg(path).arg("-");
            if let Ok(output) =
                run_command_with_timeout(&mut pdftotext_cmd, Duration::from_secs(30))
            {
                if output.status.success() {
                    let text = String::from_utf8_lossy(&output.stdout);
                    let cleaned = clean_extracted_text(&text);
                    if !cleaned.trim().is_empty() {
                        digital_text = cleaned;
                    }
                }
            }
        }
    }

    (digital_text, digital_err)
}

pub(super) fn finalize_pdf_with_digital_fallback(
    ocr_result: Option<(String, &'static str)>,
    digital_text: String,
    digital_err: Option<anyhow::Error>,
) -> Result<(String, &'static str)> {
    if let Some((ocr_text, method)) = ocr_result {
        return Ok((ocr_text, method));
    }
    if !digital_text.trim().is_empty() {
        return Ok((digital_text, "digital"));
    }
    if let Some(err) = digital_err {
        return Err(err);
    }
    Ok((digital_text, "digital"))
}

/// Extract clean text from a PDF file, returning `(text, parse_method)`.
pub fn extract_text_from_pdf_with_method(
    path: &Path,
    ocr: OcrEngine,
) -> Result<(String, &'static str)> {
    let (digital_text, digital_err) = extract_digital_pdf_text(path);

    if is_text_quality_sufficient(&strip_markdown(&digital_text)) {
        return Ok((digital_text, "digital"));
    }

    let ocr_result = run_ocr_fallback_with_method(path, ocr);
    finalize_pdf_with_digital_fallback(ocr_result, digital_text, digital_err)
}

/// Extract clean text from a PDF file using the configured OCR engine when digital text fails the quality gate.
pub fn extract_text_from_pdf_with_ocr(path: &Path, ocr: OcrEngine) -> Result<String> {
    extract_text_from_pdf_with_method(path, ocr).map(|(t, _)| t)
}

/// Extract clean text from a PDF file, preferring `pdf_oxide` markdown extraction and falling back to `pdftotext -layout`.
pub fn extract_text_from_pdf(path: &Path) -> Result<String> {
    extract_text_from_pdf_with_ocr(path, OcrEngine::from_env())
}
