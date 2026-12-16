use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use anyhow::{Context, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;

use super::OcrEngine;

fn dictionary() -> &'static HashSet<&'static str> {
    static DICT: OnceLock<HashSet<&'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        include_str!("../words.txt")
            .lines()
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .collect()
    })
}

/// Returns `true` when digital PDF text is rich and linguistically valid enough to skip OCR.
pub fn is_text_quality_sufficient(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.len() < 150 {
        return false;
    }
    if !trimmed.contains('@') {
        return false;
    }

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() < 30 {
        return false;
    }

    let mut total_chars = 0usize;
    let mut printable_chars = 0usize;
    for c in trimmed.chars() {
        total_chars += 1;
        if !c.is_control() || c.is_whitespace() {
            printable_chars += 1;
        }
    }
    if total_chars == 0 || (printable_chars as f64 / total_chars as f64) <= 0.85 {
        return false;
    }

    let dict = dictionary();
    let mut total_alpha = 0usize;
    let mut valid_alpha = 0usize;
    let mut total_lower = 0usize;
    let mut valid_lower = 0usize;

    for w in &words {
        if w.contains('@') || w.contains("://") || w.to_ascii_lowercase().starts_with("www.") {
            continue;
        }
        let cleaned = w.trim_matches(|c: char| !c.is_alphabetic());
        if cleaned.chars().count() < 2 || !cleaned.chars().all(|c| c.is_ascii_alphabetic()) {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        let in_dict = dict.contains(lower.as_str());
        total_alpha += 1;
        if in_dict {
            valid_alpha += 1;
        }
        if w.chars().next().is_some_and(|c| c.is_lowercase()) {
            total_lower += 1;
            if in_dict {
                valid_lower += 1;
            }
        }
    }

    if total_lower >= 20 && (valid_lower as f64 / total_lower as f64) < 0.85 {
        return false;
    }
    if total_alpha >= 25 && (valid_alpha as f64 / total_alpha as f64) < 0.70 {
        return false;
    }

    let lower_text = trimmed.to_ascii_lowercase();
    if lower_text.contains("@giail.")
        || lower_text.contains(".coi")
        || lower_text.contains("@yaho.coi")
    {
        return false;
    }

    true
}

fn find_cli_binary(name: &str) -> Option<PathBuf> {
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

fn no_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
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

fn screenshot_pdf_pages(lit_bin: &Path, path: &Path, out_dir: &Path) -> Vec<PathBuf> {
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

fn run_lit_batch_parse_dir(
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
        .arg("--ocr-backend")
        .arg(backend)
        .arg("-q");
    if recursive {
        cmd.arg("--recursive");
    }
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn read_combined_txt_dir(dir: &Path) -> Option<String> {
    let txt_files = collect_sorted_files_with_ext(dir, "txt");
    if txt_files.is_empty() {
        return None;
    }
    let mut combined = String::new();
    for p in txt_files {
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

fn run_lit_ocr(path: &Path, backend: &str) -> Option<String> {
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

fn run_indra_ocr(path: &Path) -> Option<String> {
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

pub(super) fn run_ocr_fallback_with_method(path: &Path, engine: OcrEngine) -> Option<(String, &'static str)> {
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

fn extract_digital_pdf_text(path: &Path) -> (String, Option<anyhow::Error>) {
    let mut digital_text = String::new();
    let mut digital_err: Option<anyhow::Error> = None;

    let mut pdftotext_cmd = std::process::Command::new("pdftotext");
    if let Ok(output) = no_window(&mut pdftotext_cmd)
        .arg("-layout")
        .arg(path)
        .arg("-")
        .output()
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            let cleaned = clean_extracted_text(&text);
            if !cleaned.trim().is_empty() {
                digital_text = cleaned;
            }
        }
    }

    if digital_text.is_empty() {
        match pdf_extract::extract_text(path)
            .with_context(|| format!("Failed to extract text from PDF at {:?}", path))
        {
            Ok(raw) => digital_text = clean_extracted_text(&raw),
            Err(e) => digital_err = Some(e),
        }
    }

    (digital_text, digital_err)
}

fn finalize_pdf_with_digital_fallback(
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
pub fn extract_text_from_pdf_with_method(path: &Path, ocr: OcrEngine) -> Result<(String, &'static str)> {
    let (digital_text, digital_err) = extract_digital_pdf_text(path);

    if is_text_quality_sufficient(&digital_text) {
        return Ok((digital_text, "digital"));
    }

    let ocr_result = run_ocr_fallback_with_method(path, ocr);
    finalize_pdf_with_digital_fallback(ocr_result, digital_text, digital_err)
}

/// Extract clean text from a PDF file using the configured OCR engine when digital text fails the quality gate.
pub fn extract_text_from_pdf_with_ocr(path: &Path, ocr: OcrEngine) -> Result<String> {
    extract_text_from_pdf_with_method(path, ocr).map(|(t, _)| t)
}

/// Extract clean text from a PDF file, preferring `pdftotext -layout` when available and falling back to `pdf_extract`.
pub fn extract_text_from_pdf(path: &Path) -> Result<String> {
    extract_text_from_pdf_with_ocr(path, OcrEngine::from_env())
}

/// Extract clean text from a DOCX file (document body + headers/footers)
pub fn extract_text_from_docx(path: &Path) -> Result<String> {
    let file = fs::File::open(path)
        .with_context(|| format!("Failed to open DOCX at {:?}", path))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("Invalid DOCX archive at {:?}", path))?;

    let mut xml_names: Vec<String> = Vec::new();
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            let name = entry.name().to_string();
            if name == "word/document.xml"
                || (name.starts_with("word/header") && name.ends_with(".xml"))
                || (name.starts_with("word/footer") && name.ends_with(".xml"))
            {
                xml_names.push(name);
            }
        }
    }
    // Put document.xml first, then headers/footers
    xml_names.sort_by(|a, b| {
        if a == "word/document.xml" {
            std::cmp::Ordering::Less
        } else if b == "word/document.xml" {
            std::cmp::Ordering::Greater
        } else {
            a.cmp(b)
        }
    });

    if xml_names.is_empty() {
        anyhow::bail!("DOCX contains no word/document.xml");
    }

    let mut combined = String::new();
    for xml_name in xml_names {
        let mut entry = archive.by_name(&xml_name)?;
        let mut xml_bytes = Vec::new();
        entry.read_to_end(&mut xml_bytes)?;
        let part_text = extract_text_from_word_xml(&xml_bytes)?;
        if !part_text.trim().is_empty() {
            if !combined.is_empty() {
                combined.push('\n');
            }
            combined.push_str(&part_text);
        }
    }

    Ok(clean_extracted_text(&combined))
}

fn extract_text_from_word_xml(xml_bytes: &[u8]) -> Result<String> {
    let mut reader = Reader::from_reader(xml_bytes);
    reader.config_mut().trim_text(false);

    let mut out = String::new();
    let mut in_text_node = false;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.local_name();
                if name.as_ref() == "t" || name.as_ref() == "delText" {
                    in_text_node = true;
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.local_name();
                if name.as_ref() == "br" || name.as_ref() == "cr" {
                    out.push('\n');
                } else if name.as_ref() == "tab" {
                    out.push('\t');
                }
            }
            Ok(Event::End(ref e)) => {
                let name = e.local_name();
                if name.as_ref() == "t" || name.as_ref() == "delText" {
                    in_text_node = false;
                } else if name.as_ref() == "p" || name.as_ref() == "tr" {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                } else if name.as_ref() == "tc"
                    && !out.ends_with('\t') && !out.ends_with('\n') {
                        out.push(' ');
                    }
            }
            Ok(Event::Text(e)) => {
                if in_text_node {
                    out.push_str(&e.xml10_content());
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if in_text_node {
                    if let Some(ch) = resolve_xml_entity(e.as_ref()) {
                        out.push(ch);
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if in_text_node {
                    out.push_str(e.as_ref());
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(anyhow::anyhow!("DOCX XML parse error: {}", err)),
            _ => {}
        }
        buf.clear();
    }

    Ok(out)
}

fn resolve_xml_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
        }
        _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

/// Extract clean text from a legacy `.doc` file (handles both HTML-disguised .doc and OLE2 binary .doc)
pub fn extract_text_from_doc(path: &Path) -> Result<String> {
    let bytes = fs::read(path)
        .with_context(|| format!("Failed to read DOC file at {:?}", path))?;

    if looks_like_html(&bytes) {
        let html = String::from_utf8_lossy(&bytes);
        return Ok(clean_extracted_text(&strip_html_to_text(&html)));
    }

    // Check if someone misnamed a .docx (PK zip) as .doc
    if bytes.starts_with(b"PK\x03\x04") {
        return extract_text_from_docx(path);
    }

    extract_text_from_ole2_doc(&bytes)
}

fn looks_like_html(bytes: &[u8]) -> bool {
    let preview_len = bytes.len().min(512);
    let preview = String::from_utf8_lossy(&bytes[..preview_len]).to_lowercase();
    preview.contains("<!doctype html") || preview.contains("<html") || preview.contains("<head")
}

fn strip_html_to_text(html: &str) -> String {
    let re_non_text = re!(
        r"(?is)<style[^>]*>.*?</style>|<script[^>]*>.*?</script>|<head[^>]*>.*?</head>|<noscript[^>]*>.*?</noscript>|<title[^>]*>.*?</title>"
    );
    let re_br = re!(r"(?i)<br\s*/?>");
    let re_block_end = re!(r"(?i)</(p|div|tr|li|h[1-6])>");
    let re_tags = re!(r"<[^>]+>");

    let s = re_non_text.replace_all(html, " ");
    let s = re_br.replace_all(&s, "\n");
    let s = re_block_end.replace_all(&s, "\n");
    let s = re_tags.replace_all(&s, " ");

    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("\r\n", "\n")
}

fn extract_text_from_ole2_doc(bytes: &[u8]) -> Result<String> {
    let cursor = Cursor::new(bytes);
    let mut comp = cfb::CompoundFile::open(cursor)
        .context("Failed to parse OLE2 Compound Document (.doc)")?;

    let mut word_doc = Vec::new();
    comp.open_stream("WordDocument")
        .context("Missing WordDocument stream in .doc")?
        .read_to_end(&mut word_doc)?;

    if word_doc.len() < 0x200 {
        anyhow::bail!("WordDocument stream too small to be a valid .doc");
    }

    let read_u16 = |buf: &[u8], off: usize| -> Option<u16> {
        buf.get(off..off + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let read_u32 = |buf: &[u8], off: usize| -> Option<u32> {
        buf.get(off..off + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };

    let flags = read_u16(&word_doc, 0x0A).unwrap_or(0);
    let table_name = if (flags & 0x0200) != 0 {
        "1Table"
    } else {
        "0Table"
    };

    // FibRgFcLcb97: fcClx at 0x01A2, lcbClx at 0x01A6
    let fc_clx = read_u32(&word_doc, 0x01A2).unwrap_or(0) as usize;
    let lcb_clx = read_u32(&word_doc, 0x01A6).unwrap_or(0) as usize;
    let ccp_text = read_u32(&word_doc, 0x004C).unwrap_or(0) as usize;

    if lcb_clx > 0 && comp.exists(table_name) {
        let mut table_stream = Vec::new();
        if comp
            .open_stream(table_name)
            .and_then(|mut s| s.read_to_end(&mut table_stream))
            .is_ok()
            && fc_clx + lcb_clx <= table_stream.len()
        {
            if let Some(parsed) =
                parse_msdoc_clx(&word_doc, &table_stream[fc_clx..fc_clx + lcb_clx], ccp_text)
            {
                if !parsed.trim().is_empty() {
                    return Ok(clean_extracted_text(&parsed));
                }
            }
        }
    }

    // Fallback: extract printable runs from WordDocument stream
    let fallback = extract_printable_runs(&word_doc);
    if fallback.trim().is_empty() {
        anyhow::bail!("Could not extract readable text from .doc");
    }
    Ok(clean_extracted_text(&fallback))
}

fn parse_msdoc_clx(word_doc: &[u8], clx: &[u8], ccp_text: usize) -> Option<String> {
    let mut pos = 0;
    // Skip any Prc (clxt == 0x01) records
    while pos < clx.len() && clx[pos] == 0x01 {
        if pos + 3 > clx.len() {
            return None;
        }
        let cb_grpprl = u16::from_le_bytes([clx[pos + 1], clx[pos + 2]]) as usize;
        pos += 3 + cb_grpprl;
    }

    // Expect Pcdt (clxt == 0x02)
    if pos + 5 > clx.len() || clx[pos] != 0x02 {
        return None;
    }
    let lcb = u32::from_le_bytes([clx[pos + 1], clx[pos + 2], clx[pos + 3], clx[pos + 4]]) as usize;
    pos += 5;
    if pos + lcb > clx.len() || lcb < 4 {
        return None;
    }
    let plc_pcd = &clx[pos..pos + lcb];
    // PlcPcd: (n + 1) * 4 bytes of CP + n * 8 bytes of PCD => lcb = 4 + 12*n
    if !(lcb - 4).is_multiple_of(12) {
        return None;
    }
    let n = (lcb - 4) / 12;
    let mut out = String::new();

    for i in 0..n {
        let cp_start = u32::from_le_bytes([
            plc_pcd[i * 4],
            plc_pcd[i * 4 + 1],
            plc_pcd[i * 4 + 2],
            plc_pcd[i * 4 + 3],
        ]) as usize;
        let cp_end = u32::from_le_bytes([
            plc_pcd[(i + 1) * 4],
            plc_pcd[(i + 1) * 4 + 1],
            plc_pcd[(i + 1) * 4 + 2],
            plc_pcd[(i + 1) * 4 + 3],
        ]) as usize;

        if cp_end <= cp_start {
            continue;
        }
        // Only read main document text if ccp_text is sensible
        if ccp_text > 0 && cp_start >= ccp_text {
            break;
        }
        let char_count = if ccp_text > 0 {
            cp_end.min(ccp_text) - cp_start
        } else {
            cp_end - cp_start
        };

        let pcd_off = (n + 1) * 4 + i * 8;
        let fc_raw = u32::from_le_bytes([
            plc_pcd[pcd_off + 2],
            plc_pcd[pcd_off + 3],
            plc_pcd[pcd_off + 4],
            plc_pcd[pcd_off + 5],
        ]);
        let f_compressed = (fc_raw & 0x4000_0000) != 0;
        let fc_val = (fc_raw & 0x3FFF_FFFF) as usize;

        if f_compressed {
            let byte_off = fc_val / 2;
            let end_off = (byte_off + char_count).min(word_doc.len());
            if byte_off < word_doc.len() {
                for &b in &word_doc[byte_off..end_off] {
                    out.push(cp1252_char(b));
                }
            }
        } else {
            let byte_off = fc_val;
            let end_off = (byte_off + char_count * 2).min(word_doc.len());
            if byte_off + 1 < word_doc.len() {
                let u16s: Vec<u16> = word_doc[byte_off..end_off]
                    .as_chunks::<2>().0.iter()
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                out.push_str(&String::from_utf16_lossy(&u16s));
            }
        }
    }

    // Normalize MS-DOC special characters (\r -> \n, \x07 table cell -> \t, \x0B soft break -> \n)
    let normalized = out
        .replace(['\r', '\x0B'], "\n")
        .replace('\x07', "\t");
    Some(normalized)
}

fn cp1252_char(b: u8) -> char {
    match b {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8A => 'Š',
        0x8B => '‹',
        0x8C => 'Œ',
        0x8E => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9A => 'š',
        0x9B => '›',
        0x9C => 'œ',
        0x9E => 'ž',
        0x9F => 'Ÿ',
        _ => b as char,
    }
}

fn extract_printable_runs(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut run = String::new();
    for &b in bytes {
        if b == b'\r' || b == b'\n' {
            if run.len() >= 4 {
                out.push_str(&run);
                out.push('\n');
            }
            run.clear();
        } else if (0x20..=0x7E).contains(&b) || b == b'\t' {
            run.push(b as char);
        } else {
            if run.len() >= 8 {
                out.push_str(&run);
                out.push(' ');
            }
            run.clear();
        }
    }
    if run.len() >= 4 {
        out.push_str(&run);
    }
    out
}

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
            if is_text_quality_sufficient(&digital_text) {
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

fn clean_extracted_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(500_000));
    for c in text.chars() {
        if matches!(
            c,
            '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2060}' | '\u{FEFF}'
        ) {
            continue;
        }
        if c == '\r' {
            out.push('\n');
        } else if matches!(c, '\t' | '\x0B' | '\x0C') {
            out.push(' ');
        } else if c == '\n' || !c.is_control() {
            out.push(c);
        }
    }

    // Collapse excessive blank lines and horizontal spaces while keeping line breaks intact
    let re_hyphen_break = re!(r"(\p{L})-\n[ ]*(\p{Ll})");
    let joined = re_hyphen_break.replace_all(&out, "$1$2");

    let re_wide_gap = re!(r" {6,}");
    let mut cleaned_lines = Vec::new();
    let mut empty_run = 0usize;
    for line in joined.lines() {
        let mut segments: Vec<String> = Vec::new();
        if let Some(m) = re_wide_gap.find(line) {
            let left = line[..m.start()].split_whitespace().collect::<Vec<_>>().join(" ");
            let right = line[m.end()..].split_whitespace().collect::<Vec<_>>().join(" ");
            if !left.is_empty()
                && !right.is_empty()
                && !left.ends_with(':')
                && !left.ends_with('-')
                && !right.starts_with(':')
                && !right.starts_with('-')
            {
                segments.push(left);
                segments.push(right);
            }
        }
        if segments.is_empty() {
            segments.push(line.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        for collapsed in segments {
            if collapsed.is_empty() {
                empty_run += 1;
                if empty_run <= 1 && !cleaned_lines.is_empty() {
                    cleaned_lines.push(String::new());
                }
            } else {
                empty_run = 0;
                cleaned_lines.push(collapsed);
            }
        }
    }

    let joined_lines = cleaned_lines.join("\n").trim().to_string();
    // Normalize stray OCR spaces around '@' inside email addresses (e.g. "user@ gmail.com" or "user @gmail.com")
    let re_space_at = re!(r"([a-zA-Z0-9._%+-])(?:\s+@\s*|@\s+)([a-zA-Z0-9.-]+\.[a-zA-Z]{2,})");
    re_space_at.replace_all(&joined_lines, "$1@$2").into_owned()
}

pub(super) fn has_usable_resume_text(text: &str) -> bool {
    let visible: usize = text.chars().filter(|c| !c.is_whitespace()).count();
    if visible < 60 {
        return false;
    }
    let alnum: usize = text.chars().filter(|c| c.is_alphanumeric()).count();
    alnum >= 40 && (alnum * 100 / visible) >= 50
}
