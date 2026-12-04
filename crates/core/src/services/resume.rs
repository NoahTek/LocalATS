use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};
use anyhow::{Context, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::Database;
use crate::get_app_data_dir;
use crate::models::{
    CandidateProfile, CandidateResume, NewCandidateProfile, NewJobApplication,
    UpdateCandidateProfile,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedResume {
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    pub tags: Vec<String>,
    pub raw_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumePreviewItem {
    pub id: String,
    pub staged_path: String,
    pub file_name: String,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    pub tags: String,
    pub raw_text: String,
    pub raw_text_len: usize,
    pub parse_method: String,
    pub status: String, // "ready" | "duplicate" | "missing_email" | "error"
    pub duplicate_candidate_id: Option<i64>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewIngestResult {
    pub items: Vec<ResumePreviewItem>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitResumeItem {
    pub staged_path: String,
    pub file_name: String,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    pub tags: Option<String>,
    pub update_if_duplicate: bool,
    #[serde(default)]
    pub raw_text: Option<String>,
    #[serde(default)]
    pub parse_method: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestedCandidateRecord {
    pub profile: CandidateProfile,
    pub resume: CandidateResume,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitIngestResult {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub submitted: usize,
    pub ingested: Vec<IngestedCandidateRecord>,
    pub errors: Vec<String>,
}

/// Normalize technical tokens that FTS tokenizers drop or split (e.g., C++, C#, .NET, Node.js).
/// Both stored FTS text and search queries pass through this so they always match consistently.
pub fn normalize_for_search(text: &str) -> String {
    let re_cpp = Regex::new(r"(?i)\bc ?\+\+").unwrap();
    let re_csharp = Regex::new(r"(?i)\bc ?#").unwrap();
    let re_fsharp = Regex::new(r"(?i)\bf ?#").unwrap();
    let re_prefix_net = Regex::new(r"(?i)\b(asp|ado|vb)\.net\b").unwrap();
    let re_bare_net = Regex::new(r"(?i)(^|[\s,;(/])\.net\b").unwrap();
    let re_dot_js = Regex::new(r"(?i)\b([a-z][a-z0-9]*)\.js\b").unwrap();

    let s = re_cpp.replace_all(text, "cplusplus");
    let s = re_csharp.replace_all(&s, "csharp");
    let s = re_fsharp.replace_all(&s, "fsharp");
    let s = re_prefix_net.replace_all(&s, "$1 dotnet");
    let s = re_bare_net.replace_all(&s, "${1}dotnet");
    let s = re_dot_js.replace_all(&s, "$1 ${1}js");
    s.into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OcrEngine {
    OcriaNano,
    Tesseract,
    IndraOcr,
    Off,
}

impl OcrEngine {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "indra-ocr" | "indra" => Self::IndraOcr,
            "tesseract" => Self::Tesseract,
            "off" | "none" | "disabled" => Self::Off,
            _ => Self::OcriaNano,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OcriaNano => "ocria-nano",
            Self::Tesseract => "tesseract",
            Self::IndraOcr => "indra-ocr",
            Self::Off => "off",
        }
    }

    pub fn from_env() -> Self {
        std::env::var("LOCALATS_OCR_ENGINE")
            .ok()
            .map(|v| Self::from_str_lossy(&v))
            .unwrap_or(Self::OcriaNano)
    }
}

pub fn resolve_ocr_engine(db: &Database) -> OcrEngine {
    if let Ok(Some(val)) = db.get_setting("ocr_engine") {
        if !val.trim().is_empty() {
            return OcrEngine::from_str_lossy(&val);
        }
    }
    OcrEngine::from_env()
}

fn dictionary() -> &'static HashSet<&'static str> {
    static DICT: OnceLock<HashSet<&'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        include_str!("words.txt")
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

fn run_lit_ocr(path: &Path, backend: &str) -> Option<String> {
    let lit_bin = find_cli_binary("lit")?;
    let tmp = tempfile::tempdir().ok()?;
    let mut shot_cmd = std::process::Command::new(&lit_bin);
    let shot_status = no_window(&mut shot_cmd)
        .arg("screenshot")
        .arg(path)
        .arg("-o")
        .arg(tmp.path())
        .arg("--dpi")
        .arg("250")
        .arg("-q")
        .status()
        .ok()?;
    if !shot_status.success() {
        return None;
    }

    let mut pages: Vec<PathBuf> = fs::read_dir(tmp.path())
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("png"))
        .collect();
    pages.sort();
    pages.truncate(8);
    if pages.is_empty() {
        return None;
    }

    let mut combined = String::new();
    for p in &pages {
        let mut parse_cmd = std::process::Command::new(&lit_bin);
        let out = no_window(&mut parse_cmd)
            .arg("parse")
            .arg("--ocr-backend")
            .arg(backend)
            .arg("-q")
            .arg(p)
            .output()
            .ok()?;
        if !out.status.success() {
            continue;
        }
        let page_txt = String::from_utf8_lossy(&out.stdout);
        if !page_txt.trim().is_empty() {
            if !combined.is_empty() {
                combined.push('\n');
            }
            combined.push_str(&page_txt);
        }
    }
    let cleaned = clean_extracted_text(&combined);
    if cleaned.trim().is_empty() {
        None
    } else {
        Some(cleaned)
    }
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

fn run_ocr_fallback_with_method(path: &Path, engine: OcrEngine) -> Option<(String, &'static str)> {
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

/// Extract clean text from a PDF file, returning `(text, parse_method)`.
pub fn extract_text_from_pdf_with_method(path: &Path, ocr: OcrEngine) -> Result<(String, &'static str)> {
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

    if is_text_quality_sufficient(&digital_text) {
        return Ok((digital_text, "digital"));
    }

    if let Some((ocr_text, method)) = run_ocr_fallback_with_method(path, ocr) {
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
                } else if name.as_ref() == "tc" {
                    if !out.ends_with('\t') && !out.ends_with('\n') {
                        out.push(' ');
                    }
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
    let re_non_text = Regex::new(
        r"(?is)<style[^>]*>.*?</style>|<script[^>]*>.*?</script>|<head[^>]*>.*?</head>|<noscript[^>]*>.*?</noscript>|<title[^>]*>.*?</title>",
    )
    .unwrap();
    let re_br = Regex::new(r"(?i)<br\s*/?>").unwrap();
    let re_block_end = Regex::new(r"(?i)</(p|div|tr|li|h[1-6])>").unwrap();
    let re_tags = Regex::new(r"<[^>]+>").unwrap();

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
    if (lcb - 4) % 12 != 0 {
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
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                out.push_str(&String::from_utf16_lossy(&u16s));
            }
        }
    }

    // Normalize MS-DOC special characters (\r -> \n, \x07 table cell -> \t, \x0B soft break -> \n)
    let normalized = out
        .replace('\r', "\n")
        .replace('\x0B', "\n")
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
    let re_hyphen_break = Regex::new(r"(\p{L})-\n[ ]*(\p{Ll})").unwrap();
    let joined = re_hyphen_break.replace_all(&out, "$1$2");

    let re_wide_gap = Regex::new(r" {6,}").unwrap();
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
    let re_space_at = Regex::new(r"([a-zA-Z0-9._%+-])(?:\s+@\s*|@\s+)([a-zA-Z0-9.-]+\.[a-zA-Z]{2,})").unwrap();
    re_space_at.replace_all(&joined_lines, "$1@$2").into_owned()
}

fn has_usable_resume_text(text: &str) -> bool {
    let visible: usize = text.chars().filter(|c| !c.is_whitespace()).count();
    if visible < 60 {
        return false;
    }
    let alnum: usize = text.chars().filter(|c| c.is_alphanumeric()).count();
    alnum >= 40 && (alnum * 100 / visible) >= 50
}

/// Parse metadata (name, email, phone, links, titles, skills) from resume text
pub fn parse_candidate_metadata(raw_text: &str, file_name: &str) -> ParsedResume {
    parse_candidate_metadata_with_aliases(raw_text, file_name, &[])
}

/// Parse metadata from resume text using both the bundled skill taxonomy and
/// custom recruiter-defined aliases.
pub fn parse_candidate_metadata_with_aliases(
    raw_text: &str,
    file_name: &str,
    custom_aliases: &[crate::services::skills::CustomSkillAlias],
) -> ParsedResume {
    let email = extract_email(raw_text);
    let phone = extract_phone(raw_text);
    let linkedin_url = extract_linkedin(raw_text);
    let (first_name, last_name) = extract_name(raw_text, file_name);
    let (current_title, current_company) = extract_experience_headline(raw_text);
    let tags = crate::services::skills::SkillTaxonomy::global()
        .extract_skills_with_aliases(raw_text, custom_aliases);

    ParsedResume {
        first_name,
        last_name,
        email,
        phone,
        linkedin_url,
        current_title,
        current_company,
        tags,
        raw_text: raw_text.to_string(),
    }
}

fn normalize_email_domain(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    let Some(at_idx) = lower.rfind('@') else {
        return lower;
    };
    let domain = &lower[at_idx + 1..];
    let fixed_domain = match domain {
        "giail.coi" | "gmail.coi" | "gmaii.com" | "gamil.com" | "gmial.com" => "gmail.com",
        "yaho.com" | "yahooo.com" => "yahoo.com",
        "hotmial.com" => "hotmail.com",
        _ => return lower,
    };
    format!("{}{}", &lower[..=at_idx], fixed_domain)
}

fn extract_email(text: &str) -> Option<String> {
    let email_re = Regex::new(r"(?i)[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}").ok()?;
    for m in email_re.find_iter(text) {
        let cand = m.as_str().to_lowercase();
        if cand.ends_with(".png")
            || cand.ends_with(".jpg")
            || cand == "user@example.com"
            || cand == "yourname@email.com"
        {
            continue;
        }
        return Some(normalize_email_domain(&cand));
    }

    // Secondary pass matching OpenATS: de-space lines containing '@' (fixes PDF glyph spacing)
    for line in text.lines() {
        if line.contains('@') {
            let despaced: String = line.chars().filter(|c| !c.is_whitespace()).collect();
            if let Some(m) = email_re.find(&despaced) {
                let cand = m.as_str().to_lowercase();
                if !cand.ends_with(".png") && !cand.ends_with(".jpg") {
                    return Some(normalize_email_domain(&cand));
                }
            }
        }
    }

    None
}

fn extract_phone(text: &str) -> Option<String> {
    // Only inspect top 1200 characters; never cross newlines ([ \t().-], not \s) per OpenATS contacts.ts
    let top_end = text
        .char_indices()
        .nth(1200)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let top_slice = &text[..top_end];

    let phone_re = Regex::new(r"(?:\+|00)?\d[\d \t().-]{7,20}\d").ok()?;
    let spaced_digits_re = Regex::new(r"(?:\d[ \t]+){5,}\d").ok()?;

    for cap in phone_re.find_iter(top_slice) {
        let mut candidate = cap.as_str().trim().to_string();
        if spaced_digits_re.is_match(&candidate) {
            // Collapse spaces between single digits (e.g., "8 8 8 8 5 8 5 6 9 5")
            let collapsed: String = candidate
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect();
            candidate = collapsed;
        }

        let digits: String = candidate.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 9 && digits.len() <= 15 {
            // Reject obvious 2-year ranges like "2015-2019" / "2018 - 2022"
            if digits.len() == 8 && (digits.starts_with("19") || digits.starts_with("20")) {
                continue;
            }
            return Some(candidate);
        }
    }
    None
}

fn extract_linkedin(text: &str) -> Option<String> {
    let linkedin_re = Regex::new(r"(?i)(?:https?://)?(?:www\.)?linkedin\.com/in/([a-zA-Z0-9_-]+)").ok()?;
    let cap = linkedin_re.captures(text)?;
    let id = cap.get(1)?.as_str();
    Some(format!("https://linkedin.com/in/{}", id))
}

const HEADER_NOISE_WORDS: &[&str] = &[
    "resume",
    "curriculum vitae",
    "cv",
    "summary",
    "profile",
    "contact",
    "phone",
    "email",
    "address",
    "page",
    "portfolio",
    "career objective",
    "objective",
    "professional summary",
    "executive summary",
    "expertise",
    "responsibility",
    "responsibilities",
    "work experience",
    "working experience",
    "experience",
    "education",
    "educational qualification",
    "academic qualification",
    "qualification",
    "qualifications",
    "naukri",
    "declaration",
    "personal details",
    "projects",
    "current designation",
    "current company",
    "current location",
    "functional area",
    "industry",
    "key skills",
    "professional certification",
    "certifications",
    "company",
    "institution",
    "passing",
    "percentage",
    "mobile",
    "completed",
    "designation",
    "location",
    "annual salary",
    "expected ctc",
    "notice period",
    "not mentioned",
    "work summary",
    "desired job",
];

const DISALLOWED_NAME_WORDS: &[&str] = &[
    "limited",
    "ltd",
    "pvt",
    "securities",
    "bank",
    "banking",
    "advisory",
    "adviser",
    "advisor",
    "broking",
    "services",
    "solutions",
    "technology",
    "technologies",
    "university",
    "college",
    "school",
    "india",
    "street",
    "nagar",
    "sector",
    "house",
    "road",
    "apartment",
    "financial",
    "current",
    "designation",
    "location",
    "annual",
    "salary",
    "degree",
    "passing",
    "percentage",
    "board",
    "marks",
    "grade",
    "examination",
    "qualification",
    "course",
    "institution",
    "curriculum",
    "details",
    "certification",
    "certifications",
    "skills",
    "experience",
    "summary",
    "objective",
    "mentioned",
    "engineer",
    "developer",
    "manager",
    "executive",
    "analyst",
    "consultant",
    "delhi",
    "mumbai",
    "chennai",
    "bangalore",
    "bengaluru",
    "hyderabad",
    "pune",
    "kolkata",
    "ahmedabad",
    "pgdfm",
    "diploma",
    "post",
    "graduate",
    "management",
    "accounting",
    "cma",
    "commerce",
    "bachelor",
    "master",
    "personal",
    "growth",
];

fn is_dotted_initial(w: &str) -> bool {
    if !w.contains('.') {
        return false;
    }
    let segments: Vec<&str> = w.split('.').filter(|s| !s.is_empty()).collect();
    !segments.is_empty()
        && segments
            .iter()
            .all(|s| s.len() == 1 && s.chars().all(|c| c.is_ascii_alphabetic()))
}

fn is_initial(word: &str) -> bool {
    let clean = word.trim();
    if clean.is_empty() {
        return false;
    }
    let no_dot = clean.strip_suffix('.').unwrap_or(clean);
    if no_dot.len() == 1 && no_dot.chars().all(|c| c.is_ascii_alphabetic()) {
        return true;
    }
    if is_dotted_initial(clean) {
        return true;
    }
    if clean.len() == 2 && clean.chars().all(|c| c.is_ascii_uppercase()) {
        return true;
    }
    false
}

fn to_title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            if is_dotted_initial(w) {
                return w.to_uppercase();
            }
            let (clean, has_dot) = if let Some(stripped) = w.strip_suffix('.') {
                (stripped, true)
            } else {
                (w, false)
            };
            if clean.chars().count() == 1 {
                let up = clean.to_uppercase();
                if has_dot {
                    format!("{up}.")
                } else {
                    up
                }
            } else {
                let mut chars = clean.chars();
                match chars.next() {
                    None => String::new(),
                    Some(first) => {
                        let rest: String = chars.as_str().to_lowercase();
                        format!("{}{}", first.to_uppercase(), rest)
                    }
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean_candidate_name_line(raw: &str) -> String {
    let mut s = raw
        .trim_start_matches(|c: char| matches!(c, '#' | '*' | '"' | '\'' | ' ' | '\t'))
        .to_string();

    if let Some(idx) = s.find(['|', ';', '•', '\t']) {
        s.truncate(idx);
    }
    if let Some(at_idx) = s.find('@') {
        if let Some(space_idx) = s[..at_idx].rfind([' ', ',', '|', ';']) {
            s.truncate(space_idx);
        } else {
            s.clear();
        }
    }
    let lower_s = s.to_lowercase();
    if let Some(http_idx) = lower_s.find("http") {
        if let Some(space_idx) = s[..http_idx].rfind([' ', ',', '|', ';']) {
            s.truncate(space_idx);
        } else {
            s.clear();
        }
    }
    for kw in [
        "present address",
        "permanent address",
        "address",
        "email",
        "phone",
        "mobile",
        "contact",
        "dob",
        "curriculum",
        "resume",
        "m.com",
        "b.com",
        "b.e",
        "b.tech",
        "mba",
        "m.sc",
        "b.sc",
    ] {
        let lower_cur = s.to_lowercase();
        if let Some(idx) = lower_cur.find(kw) {
            s.truncate(idx);
        }
    }

    let dot_leading = Regex::new(r"\b([a-zA-Z])\.([a-zA-Z]{2,})\b").unwrap();
    let dot_trailing = Regex::new(r"\b([a-zA-Z]{2,})\.([a-zA-Z])\b").unwrap();
    let s = dot_leading.replace_all(&s, "$1. $2");
    let s = dot_trailing.replace_all(&s, "$1 $2.");

    let mut valid_words = Vec::new();
    let raw_words: Vec<&str> = s.split_whitespace().collect();
    for (i, w) in raw_words.iter().enumerate() {
        if w.chars().any(|c| c.is_ascii_digit()) {
            break;
        }
        if w.len() == 1 && raw_words.get(i + 1).is_some_and(|n| n.chars().any(|c| c.is_ascii_digit())) {
            break;
        }
        let cleaned: String = w
            .chars()
            .filter(|c| c.is_ascii_alphabetic() || *c == '.' || *c == '-')
            .collect();
        let trimmed = cleaned.trim_matches(|c: char| matches!(c, '.' | '-' | ' ' | ':'));
        if trimmed.is_empty() {
            continue;
        }
        let lower_w = trimmed.to_lowercase();
        if valid_words.is_empty()
            && matches!(
                lower_w.as_str(),
                "mr" | "mrs" | "ms" | "miss" | "dr" | "prof" | "shri" | "smt"
            )
        {
            continue;
        }
        if matches!(
            lower_w.as_str(),
            "no" | "flat" | "plot" | "door" | "street" | "road" | "nagar" | "sector"
                | "current" | "designation" | "location" | "financial" | "adviser" | "advisor"
        ) {
            break;
        }
        // Preserve trailing dot for single-letter or dotted initials like "K." or "V.K."
        if cleaned.ends_with('.') && (trimmed.len() == 1 || is_dotted_initial(trimmed)) {
            valid_words.push(format!("{trimmed}."));
        } else {
            valid_words.push(trimmed.to_string());
        }
    }

    valid_words.join(" ")
}

fn is_valid_candidate_name(val: &str) -> bool {
    let trimmed = val.trim();
    if trimmed.len() < 3 || trimmed.len() > 38 {
        return false;
    }
    let lower = trimmed.to_lowercase();
    for noise in HEADER_NOISE_WORDS {
        if lower == *noise || lower.starts_with(noise) || lower.contains(noise) {
            return false;
        }
    }
    for prep in ["of ", "the ", "and ", "for ", "in ", "at ", "to "] {
        if lower.starts_with(prep) {
            return false;
        }
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.is_empty() || words.len() > 4 {
        return false;
    }
    for w in &words {
        let lw = w.trim_matches('.').to_lowercase();
        if DISALLOWED_NAME_WORDS.contains(&lw.as_str()) {
            return false;
        }
    }
    trimmed.chars().any(|c| c.is_alphabetic())
}

fn deduce_name_from_filename(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Candidate");

    let mut s = stem.to_string();
    if let Some(rest) = s.strip_prefix("Naukri_").or_else(|| s.strip_prefix("naukri_")) {
        s = rest.to_string();
    }
    let re_brackets = Regex::new(r"\[.*?\]").unwrap();
    let re_camel = Regex::new(r"([a-z])([A-Z])").unwrap();
    let s = re_brackets.replace_all(&s, " ");
    let s = re_camel.replace_all(&s, "$1 $2");
    let normalized = s.replace(['_', '-', '.'], " ");

    let filtered: Vec<String> = normalized
        .split_whitespace()
        .filter(|w| {
            let lw = w.to_lowercase();
            !matches!(
                lw.as_str(),
                "resume" | "cv" | "draft" | "final" | "v1" | "v2" | "updated" | "naukri"
            ) && !lw.contains("gmaildotcom")
                && !lw.contains('@')
                && !w.chars().any(|c| c.is_ascii_digit())
        })
        .map(to_title_case)
        .collect();

    if filtered.is_empty() {
        "Unknown Candidate".to_string()
    } else {
        filtered.join(" ")
    }
}

fn split_full_name(full_name: &str) -> (String, String) {
    let words: Vec<&str> = full_name.split_whitespace().collect();
    match words.len() {
        0 => ("Unknown".to_string(), "Candidate".to_string()),
        1 => (words[0].to_string(), String::new()),
        _ => {
            if is_initial(words[0]) {
                let mut i = 0;
                while i < words.len() && is_initial(words[i]) {
                    i += 1;
                }
                if i < words.len() {
                    let first = words[i].to_string();
                    let mut rest: Vec<&str> = words[i + 1..].to_vec();
                    rest.extend_from_slice(&words[..i]);
                    return (first, rest.join(" "));
                }
            }
            (words[0].to_string(), words[1..].join(" "))
        }
    }
}

fn extract_name(text: &str, file_name: &str) -> (String, String) {
    let name_prefix_re =
        Regex::new(r"(?i)^\s*(?:name|candidate\s*name)\s*[:\-]\s*([^\n\r,;]{2,40})").unwrap();

    // Tier 1: Explicit "Name :" or "Candidate Name :" label in text
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if let Some(cap) = name_prefix_re.captures(trimmed) {
            if let Some(m) = cap.get(1) {
                let cleaned = clean_candidate_name_line(m.as_str());
                if is_valid_candidate_name(&cleaned) {
                    return split_full_name(&to_title_case(&cleaned));
                }
            }
        }
    }

    let mut lines: Vec<String> = Vec::new();
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Split wide multi-column layout gaps (e.g. from `pdftotext -layout`)
        if let Some(wide_idx) = raw_line.find("      ") {
            let right_part = raw_line[wide_idx..].trim();
            if !right_part.starts_with(':') && !right_part.starts_with('-') {
                let left_part = raw_line[..wide_idx].trim();
                if !left_part.is_empty() {
                    lines.push(left_part.to_string());
                    lines.push(right_part.to_string());
                    continue;
                }
            }
        }
        lines.push(trimmed.to_string());
    }

    // Tier 2: Match top lines against normalized filename tokens (with multi-line continuation)
    let fn_name = deduce_name_from_filename(file_name);
    let fn_tokens: Vec<String> = fn_name
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .filter(|w| w.len() >= 3)
        .collect();

    for (i, line) in lines.iter().take(12).enumerate() {
        let cleaned = clean_candidate_name_line(line);
        if !is_valid_candidate_name(&cleaned) {
            continue;
        }
        let lower_clean = cleaned.to_lowercase();
        for tok in &fn_tokens {
            if lower_clean.contains(tok.as_str()) {
                for offset in [1usize, 2usize] {
                    if let Some(next_line) = lines.get(i + offset) {
                        let next_clean = clean_candidate_name_line(next_line);
                        if is_valid_candidate_name(&next_clean)
                            && next_clean.split_whitespace().count() == 1
                            && fn_tokens.iter().any(|t| t.eq_ignore_ascii_case(&next_clean))
                        {
                            return split_full_name(&to_title_case(&format!(
                                "{cleaned} {next_clean}"
                            )));
                        }
                    }
                }
                return split_full_name(&to_title_case(&cleaned));
            }
        }
    }

    // Tier 3: First clean 2-4 word line in top 10 lines that is not noise/heading
    for line in lines.iter().take(10) {
        let trimmed = line.trim();
        if trimmed.ends_with(':') {
            continue;
        }
        let cleaned = clean_candidate_name_line(trimmed);
        if is_valid_candidate_name(&cleaned) && cleaned.split_whitespace().count() >= 2 {
            return split_full_name(&to_title_case(&cleaned));
        }
    }

    // Tier 4: Fallback to normalized filename
    if fn_name != "Unknown Candidate" {
        return split_full_name(&fn_name);
    }

    ("Unknown".to_string(), "Candidate".to_string())
}

fn is_blank_placeholder(val: &str) -> bool {
    let lower = val.trim().to_lowercase();
    lower.is_empty()
        || matches!(lower.as_str(), "-" | "n/a" | "na" | "none" | "nil" | "not mentioned")
}

fn extract_experience_headline(text: &str) -> (Option<String>, Option<String>) {
    let (mut found_title, mut found_company) = extract_experience_headline_raw(text);
    if let Some(ref mut c) = found_company {
        if let Some(idx) = c.to_lowercase().find(" as an ") {
            let role = c[idx + 7..].trim().to_string();
            *c = c[..idx].trim().to_string();
            if found_title.as_deref() == Some("Working") || found_title.is_none() {
                found_title = Some(role);
            }
        } else if let Some(idx) = c.to_lowercase().find(" as a ") {
            let role = c[idx + 6..].trim().to_string();
            *c = c[..idx].trim().to_string();
            if found_title.as_deref() == Some("Working") || found_title.is_none() {
                found_title = Some(role);
            }
        }
    }
    (
        found_title
            .map(|t| clean_headline_field(&t))
            .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("working")),
        found_company
            .map(|c| clean_headline_field(&c))
            .filter(|c| !c.is_empty()),
    )
}

fn extract_experience_headline_raw(text: &str) -> (Option<String>, Option<String>) {
    let mut found_title = None;
    let mut found_company = None;

    // Tier 1: Explicit key-value labels in the top 40 lines
    for line in text.lines().take(40) {
        let trimmed = line.trim();
        let lower = trimmed.to_lowercase();

        if found_title.is_none() {
            for prefix in [
                "current designation:",
                "designation:",
                "current title:",
                "job title:",
                "role:",
                "position:",
            ] {
                if lower.starts_with(prefix) {
                    let val = trimmed[prefix.len()..].trim();
                    if !is_blank_placeholder(val) && val.len() <= 80 {
                        found_title = Some(val.to_string());
                    }
                    break;
                }
            }
        }

        if found_company.is_none() {
            for prefix in [
                "current company:",
                "company:",
                "organization:",
                "employer:",
            ] {
                if lower.starts_with(prefix) {
                    let val = trimmed[prefix.len()..].trim();
                    if !is_blank_placeholder(val) && val.len() <= 80 {
                        found_company = Some(val.to_string());
                    }
                    break;
                }
            }
        }

        if found_title.is_some() && found_company.is_some() {
            return (found_title, found_company);
        }
    }

    // Tier 1b: "Working as <Title> at/with/in <Company>" or "Working with <Company>"
    if found_company.is_none() {
        for line in text.lines().take(45) {
            let trimmed = line.trim();
            if trimmed.len() > 120 {
                continue;
            }
            let lower = trimmed.to_lowercase();
            for pat in [
                "currently working with ",
                "currently working at ",
                "working with ",
                "working at ",
                "worked with ",
                "worked at ",
            ] {
                if let Some(idx) = lower.find(pat) {
                    let after = trimmed[idx + pat.len()..].trim();
                    let cand = after
                        .split(['.', '|', '\n'])
                        .next()
                        .unwrap_or("")
                        .trim();
                    if !cand.is_empty() && cand.len() <= 70 && looks_like_company(cand) {
                        found_company = Some(cand.to_string());
                        break;
                    }
                }
            }
            if found_company.is_some() {
                break;
            }
        }
    }

    // Tier 2: Experience-section first-entry parser
    let exp_lines = extract_first_experience_lines(text);
    for (idx, line) in exp_lines.iter().enumerate() {
        let clean = strip_trailing_date_range(line);
        if clean.is_empty() || clean.len() > 90 {
            continue;
        }

        // Pattern A: "Title at Company" or "Title @ Company"
        if let Some((left, right)) = split_title_at_company(&clean) {
            if found_title.is_none() && !is_blank_placeholder(&left) {
                found_title = Some(left);
            }
            if found_company.is_none() && !is_blank_placeholder(&right) {
                found_company = Some(right);
            }
            if found_title.is_some() && found_company.is_some() {
                return (found_title, found_company);
            }
        }

        // Pattern B: Pipe-separated "A | B"
        if clean.contains('|') {
            let parts: Vec<&str> = clean
                .split('|')
                .map(str::trim)
                .filter(|p| !p.is_empty() && !looks_like_date_range(p))
                .collect();
            for part in parts {
                if found_company.is_none() && looks_like_company(part) {
                    found_company = Some(part.to_string());
                } else if found_title.is_none() && looks_like_title(part) {
                    found_title = Some(part.to_string());
                }
            }
            if found_title.is_some() && found_company.is_some() {
                return (found_title, found_company);
            }
        }

        // Pattern C: Standalone company or title line
        if found_company.is_none() && looks_like_company(&clean) {
            found_company = Some(clean.clone());
            // Check adjacent line for title
            if found_title.is_none() {
                for adj in [idx.checked_sub(1), Some(idx + 1)].into_iter().flatten() {
                    if let Some(adj_line) = exp_lines.get(adj) {
                        let adj_clean = strip_trailing_date_range(adj_line);
                        if looks_like_title(&adj_clean) && !looks_like_company(&adj_clean) {
                            found_title = Some(adj_clean);
                            break;
                        }
                    }
                }
            }
        } else if found_title.is_none() && looks_like_title(&clean) && !looks_like_company(&clean) {
            found_title = Some(clean);
        }

        if found_title.is_some() && found_company.is_some() {
            return (found_title, found_company);
        }
    }

    // Tier 3: Top-of-resume standalone title or common title keyword fallback
    if found_title.is_none() {
        for line in text.lines().skip(1).take(7) {
            let trimmed = line.trim();
            if !trimmed.is_empty()
                && trimmed.len() <= 60
                && !trimmed.contains('@')
                && looks_like_title(trimmed)
                && !looks_like_company(trimmed)
            {
                found_title = Some(trimmed.to_string());
                break;
            }
        }
    }

    if found_title.is_none() {
        let lower = text.to_lowercase();
        let common_titles = [
            "staff backend engineer",
            "principal software engineer",
            "senior software engineer",
            "software engineer",
            "senior backend engineer",
            "backend engineer",
            "backend developer",
            "frontend engineer",
            "frontend developer",
            "full stack developer",
            "full stack engineer",
            "marketing manager",
            "assistant brand manager",
            "brand manager",
            "salesforce developer",
            "data engineer",
            "data scientist",
            "product manager",
            "devops engineer",
            "relationship manager",
            "equity dealer",
            "equity advisor",
            "financial analyst",
            "business development executive",
            "business development manager",
            "sales executive",
            "accounts executive",
            "accountant",
        ];

        for title in common_titles {
            if lower.contains(title) {
                found_title = Some(to_title_case(title));
                break;
            }
        }
    }

    if let (Some(ref t), Some(ref mut c)) = (&found_title, &mut found_company) {
        let _ = t;
        if let Some(idx) = c.to_lowercase().find(" as an ") {
            let role = c[idx + 7..].trim().to_string();
            *c = c[..idx].trim().to_string();
            if found_title.as_deref() == Some("Working") || found_title.is_none() {
                found_title = Some(role);
            }
        } else if let Some(idx) = c.to_lowercase().find(" as a ") {
            let role = c[idx + 6..].trim().to_string();
            *c = c[..idx].trim().to_string();
            if found_title.as_deref() == Some("Working") || found_title.is_none() {
                found_title = Some(role);
            }
        }
    }

    (
        found_title
            .map(|t| clean_headline_field(&t))
            .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("working")),
        found_company
            .map(|c| clean_headline_field(&c))
            .filter(|c| !c.is_empty()),
    )
}

fn clean_headline_field(s: &str) -> String {
    // Collapse all whitespace (tabs, NBSP, multiple spaces) first
    let mut out = s.split_whitespace().collect::<Vec<_>>().join(" ");

    for _ in 0..3 {
        let trimmed = out
            .trim()
            .trim_start_matches(|c: char| {
                matches!(
                    c,
                    '❖' | '\u{f0d8}' | '\u{f0b7}' | '•' | '·' | '-' | '*' | '▪' | '▸' | '►' | '➢' | '●' | '○' | '➤'
                )
            })
            .trim()
            .to_string();
        out = trimmed;

        if let Some(rest) = out.strip_prefix(|c: char| c.is_ascii_digit()) {
            if let Some(after_sep) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) {
                out = after_sep.trim().to_string();
            }
        }

        let lower = out.to_lowercase();
        for prefix in [
            "current designation:",
            "designation:-",
            "designation :",
            "designation:",
            "employer:",
            "company :",
            "company:",
            "role :",
            "role -",
            "role:",
            "worked as ",
        ] {
            if lower.starts_with(prefix) {
                out = out[prefix.len()..].trim().to_string();
                break;
            }
        }
    }

    // Strip ": As <Role>" suffix (e.g. "HDFC Securities Ltd. : As Relationship Manager")
    if let Some(idx) = out.to_lowercase().find(" : as ") {
        out = out[..idx].trim().to_string();
    }
    // Strip " as <Role>" suffix on company names (e.g. "VKALP Bpo Services as process associate in")
    if let Some(idx) = out.to_lowercase().find(" as ") {
        out = out[..idx].trim().to_string();
    }
    // Strip "(currently working ...)" suffix
    if let Some(idx) = out.to_lowercase().find("(currently working") {
        out = out[..idx].trim().to_string();
    }

    // Strip unparenthesized trailing date ranges like "May 2018 - Till Date"
    let months = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
        "january", "february", "march", "april", "june", "july", "august", "september",
        "october", "november", "december",
    ];
    let lower_out = out.to_lowercase();
    for m in months {
        let needle = format!(" {m} ");
        if let Some(idx) = lower_out.find(&needle) {
            if looks_like_date_range(&out[idx..]) {
                out = out[..idx].trim().to_string();
                break;
            }
        }
    }

    out = strip_trailing_date_range(&out);
    out.trim_end_matches(|c: char| matches!(c, ':' | '-' | '–' | '—'))
        .trim()
        .to_string()
}

fn extract_first_experience_lines(text: &str) -> Vec<String> {
    const EXP_HEADERS: &[&str] = &[
        "work experience",
        "professional experience",
        "experience",
        "employment",
        "employment history",
        "career history",
        "work history",
    ];
    const STOP_HEADERS: &[&str] = &[
        "education",
        "academic",
        "skills",
        "key skills",
        "technical skills",
        "projects",
        "certifications",
        "personal",
        "declaration",
        "languages",
    ];

    let mut lines = Vec::new();
    let mut in_exp = false;

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        let clean_hdr = lower.trim_end_matches(':').trim();

        if !in_exp {
            if EXP_HEADERS.contains(&clean_hdr) {
                in_exp = true;
            }
            continue;
        }

        if STOP_HEADERS.iter().any(|h| clean_hdr.starts_with(h)) {
            break;
        }

        lines.push(trimmed.to_string());
        if lines.len() >= 8 {
            break;
        }
    }

    lines
}

fn strip_trailing_date_range(s: &str) -> String {
    // Strip trailing "(Aug 2016 - Aug 2017)" or "- Jan 2019 to Present"
    let mut out = s.trim().to_string();
    if let Some(idx) = out.rfind('(') {
        let tail = &out[idx..];
        if looks_like_date_range(tail) {
            out = out[..idx].trim().to_string();
        }
    }
    out.trim_end_matches(|c: char| matches!(c, '-' | '|' | '–' | '—' | ','))
        .trim()
        .to_string()
}

fn looks_like_date_range(s: &str) -> bool {
    let lower = s.to_lowercase();
    let has_month_or_year = lower.contains("20")
        || lower.contains("19")
        || lower.contains("present")
        || lower.contains("till date")
        || lower.contains("current");
    let has_sep = lower.contains('-') || lower.contains(" to ") || lower.contains('–');
    has_month_or_year && has_sep
}

fn split_title_at_company(s: &str) -> Option<(String, String)> {
    for sep in [" at ", " @ "] {
        if let Some(idx) = s.to_lowercase().find(sep) {
            let left = s[..idx].trim().to_string();
            let right = s[idx + sep.len()..].trim().to_string();
            if !left.is_empty() && !right.is_empty() && left.len() <= 60 && right.len() <= 60 {
                return Some((left, right));
            }
        }
    }
    None
}

fn looks_like_company(s: &str) -> bool {
    let lower = s.to_lowercase();
    let words = s.split_whitespace().count();
    if words == 0 || words > 8 {
        return false;
    }
    if lower.starts_with("responsible")
        || lower.starts_with("working")
        || lower.starts_with("provide ")
        || lower.starts_with("a ")
        || lower.starts_with("an ")
        || lower.starts_with("the ")
        || lower.contains("financial planning")
        || lower.contains("for customers")
        || lower.contains("for clients")
        || lower.contains("group of people")
    {
        return false;
    }
    const COMPANY_TOKENS: &[&str] = &[
        "ltd",
        "limited",
        "pvt",
        "private",
        "securities",
        "bank",
        "financial",
        "technologies",
        "solutions",
        "services",
        "corp",
        "inc",
        "llp",
        "markets",
        "broking",
        "capital",
        "group",
        "ventures",
        "consultancy",
        "sharekhan",
        "zerodha",
        "motilal",
        "icici",
        "kotak",
        "hdfc",
        "sbicap",
        "iifl",
        "geojit",
        "bonanza",
        "religare",
        "edelweiss",
    ];
    COMPANY_TOKENS.iter().any(|tok| {
        lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == *tok)
    })
}

fn looks_like_title(s: &str) -> bool {
    let lower = s.to_lowercase();
    let words = s.split_whitespace().count();
    if words == 0 || words > 7 {
        return false;
    }
    const TITLE_TOKENS: &[&str] = &[
        "engineer",
        "developer",
        "manager",
        "analyst",
        "dealer",
        "advisor",
        "adviser",
        "executive",
        "consultant",
        "associate",
        "officer",
        "lead",
        "specialist",
        "accountant",
        "trader",
        "broker",
        "representative",
        "coordinator",
        "director",
        "head",
        "architect",
        "intern",
    ];
    TITLE_TOKENS.iter().any(|tok| {
        lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == *tok)
    })
}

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
                let mut entry = match archive.by_index(idx) {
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
                if let Err(err) = entry.read_to_end(&mut bytes) {
                    errors.push(format!("{entry_name}: {err}"));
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

    for (file_path, display_name) in files {
        let id = Uuid::new_v4().to_string();
        match extract_text_from_file_with_method(&file_path, resolve_ocr_engine(db)) {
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
            source: Some(existing.source.clone()),
            tags: if parsed.tags.is_empty() {
                existing.tags.clone()
            } else {
                Some(parsed.tags.join(", "))
            },
            notes: existing.notes.clone(),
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
        if require_staged_dir {
            let valid = match (&canonical_staging, src_path.canonicalize()) {
                (Some(staging), Ok(canonical_src)) => canonical_src.starts_with(staging),
                _ => false,
            };
            if !valid {
                errors.push(format!(
                    "{}: invalid or expired staged file reference",
                    item.file_name
                ));
                continue;
            }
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
                            source: Some(source_str.clone()),
                            tags: clean_tags.clone().or(existing.tags.clone()),
                            notes: existing.notes.clone(),
                        },
                    )?;
                    return Ok((upd, false, false));
                }
            }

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

    let new_profile = NewCandidateProfile {
        first_name: parsed.first_name.clone(),
        last_name: parsed.last_name.clone(),
        email: parsed.email.clone(),
        phone: parsed.phone.clone(),
        linkedin_url: parsed.linkedin_url.clone(),
        current_company: parsed.current_company.clone(),
        current_title: parsed.current_title.clone(),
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
