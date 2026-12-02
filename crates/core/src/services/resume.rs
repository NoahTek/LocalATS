use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use anyhow::{Context, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::Database;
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
    pub raw_text_len: usize,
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

/// Extract clean text from a PDF file
pub fn extract_text_from_pdf(path: &Path) -> Result<String> {
    let text = pdf_extract::extract_text(path)
        .with_context(|| format!("Failed to extract text from PDF at {:?}", path))?;
    Ok(clean_extracted_text(&text))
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
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "pdf" => extract_text_from_pdf(path),
        "docx" => extract_text_from_docx(path),
        "doc" => extract_text_from_doc(path),
        _ => {
            // Sniff magic bytes
            let mut header = [0u8; 8];
            if let Ok(mut f) = fs::File::open(path) {
                let _ = f.read(&mut header);
            }
            if header.starts_with(b"%PDF") {
                extract_text_from_pdf(path)
            } else if header.starts_with(b"PK\x03\x04") {
                extract_text_from_docx(path)
            } else if header.starts_with(b"\xD0\xCF\x11\xE0") || looks_like_html(&header) {
                extract_text_from_doc(path)
            } else {
                anyhow::bail!("Unsupported resume file format: {:?}", path)
            }
        }
    }
}

fn clean_extracted_text(text: &str) -> String {
    // Replace null bytes or irregular control characters while keeping newlines and tabs
    text.chars()
        .filter(|c| *c == '\n' || *c == '\r' || *c == '\t' || !c.is_control())
        .map(|c| if c == '\r' { '\n' } else { c })
        .collect()
}

/// Parse metadata (name, email, phone, links, titles, skills) from resume text
pub fn parse_candidate_metadata(raw_text: &str, file_name: &str) -> ParsedResume {
    let email = extract_email(raw_text);
    let phone = extract_phone(raw_text);
    let linkedin_url = extract_linkedin(raw_text);
    let (first_name, last_name) = extract_name(raw_text, file_name);
    let (current_title, current_company) = extract_experience_headline(raw_text);
    let tags = extract_skill_tags(raw_text);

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

fn extract_email(text: &str) -> Option<String> {
    let email_re = Regex::new(r"(?i)[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}").ok()?;
    let matched = email_re.find(text)?.as_str().to_lowercase();

    // Domain typo correction matching OpenATS heuristics
    let normalized = if matched.ends_with("@gmail.coi") || matched.ends_with("@gamil.com") || matched.ends_with("@gmial.com") {
        matched.replace("@gmail.coi", "@gmail.com")
            .replace("@gamil.com", "@gmail.com")
            .replace("@gmial.com", "@gmail.com")
    } else {
        matched
    };

    Some(normalized)
}

fn extract_phone(text: &str) -> Option<String> {
    // Only inspect top 1000 characters to prevent matching date ranges or IDs
    let top_end = text
        .char_indices()
        .nth(1000)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let top_slice = &text[..top_end];

    let phone_re = Regex::new(r"(?:\+|00)?\d[\d\s().-]{7,18}\d").ok()?;
    for cap in phone_re.find_iter(top_slice) {
        let candidate = cap.as_str().trim();
        let digits: String = candidate.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 9 && digits.len() <= 15 {
            return Some(candidate.to_string());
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

fn extract_name(text: &str, file_name: &str) -> (String, String) {
    // 1. Try finding a candidate name in the top 10 non-empty lines
    for line in text.lines().take(15) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.len() < 3 || trimmed.len() > 40 {
            continue;
        }

        let lower = trimmed.to_lowercase();
        if lower.contains("resume")
            || lower.contains("curriculum vitae")
            || lower.contains("page ")
            || lower.contains("@")
            || lower.contains("http")
            || lower.contains("phone")
            || lower.contains("email")
            || lower.contains("profile")
        {
            continue;
        }

        let words: Vec<&str> = trimmed.split_whitespace().collect();
        if words.len() >= 2 && words.len() <= 4 {
            // Check if words start with uppercase and look like names
            let all_names = words.iter().all(|w| {
                let first_char = w.chars().next().unwrap_or(' ');
                first_char.is_alphabetic() && first_char.is_uppercase() && !w.contains(|c: char| c.is_ascii_digit())
            });

            if all_names {
                let first = words[0].to_string();
                let last = words[1..].join(" ");
                return (first, last);
            }
        }
    }

    // 2. Fallback: Parse from filename (e.g., "Naukri_BankarSaurabh[2y_6m].pdf" or "Jane_Smith_CV.pdf")
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Candidate");

    let clean_stem = stem
        .replace("Naukri_", "")
        .replace("Resume_", "")
        .replace("_Resume", "")
        .replace("_CV", "")
        .replace("-CV", "");

    // Split on bracket if any (e.g. "[2y_6m]")
    let base = clean_stem.split('[').next().unwrap_or(&clean_stem);
    let parts: Vec<&str> = base.split(|c| c == '_' || c == '-' || c == ' ').filter(|s| !s.is_empty()).collect();

    if parts.len() >= 2 {
        (parts[0].to_string(), parts[1..].join(" "))
    } else if !parts.is_empty() {
        (parts[0].to_string(), "Candidate".to_string())
    } else {
        ("Unknown".to_string(), "Candidate".to_string())
    }
}

fn extract_experience_headline(text: &str) -> (Option<String>, Option<String>) {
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
    ];

    let mut found_title = None;
    for title in common_titles {
        if lower.contains(title) {
            // Capitalize title
            let capitalized = title
                .split_whitespace()
                .map(|w| {
                    let mut c = w.chars();
                    match c.next() {
                        None => String::new(),
                        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    }
                })
                .collect::<Vec<String>>()
                .join(" ");
            found_title = Some(capitalized);
            break;
        }
    }

    // Simple heuristic for current company
    let mut found_company = None;
    for line in text.lines().take(30) {
        let trimmed = line.trim();
        if (trimmed.starts_with("Company:") || trimmed.starts_with("Current Company:")) && trimmed.len() > 9 {
            let comp = trimmed.split(':').nth(1).unwrap_or("").trim();
            if !comp.is_empty() {
                found_company = Some(comp.to_string());
                break;
            }
        }
    }

    (found_title, found_company)
}

fn extract_skill_tags(text: &str) -> Vec<String> {
    let skill_keywords = [
        "Rust", "Python", "Go", "Golang", "Java", "C++", "C#", ".NET", "JavaScript", "TypeScript",
        "React", "Node.js", "Next.js", "Docker", "Kubernetes", "AWS", "PostgreSQL", "SQLite",
        "Redis", "Kafka", "GraphQL", "REST API", "FMCG", "Brand Strategy", "Salesforce",
        "Apex", "LWC", "Lightning", "Digital Marketing", "SEO", "Trade Marketing",
    ];

    let mut detected = Vec::new();
    let lower_text = text.to_lowercase();

    for skill in skill_keywords {
        let matched = match skill {
            "C++" => Regex::new(r"(?i)(?:^|[^a-z0-9])c ?\+\+(?:[^a-z0-9]|$)")
                .map(|re| re.is_match(&lower_text))
                .unwrap_or(false),
            "C#" => Regex::new(r"(?i)(?:^|[^a-z0-9])c ?#(?:[^a-z0-9]|$)")
                .map(|re| re.is_match(&lower_text))
                .unwrap_or(false),
            ".NET" => Regex::new(r"(?i)(?:^|[\s,;/(\[])(?:asp\.net|\.net)\b")
                .map(|re| re.is_match(&lower_text))
                .unwrap_or(false),
            _ => {
                let skill_lower = skill.to_lowercase();
                let pattern = format!(r"(?i)\b{}\b", regex::escape(&skill_lower));
                Regex::new(&pattern)
                    .map(|re| re.is_match(&lower_text))
                    .unwrap_or(false)
            }
        };
        if matched {
            detected.push(skill.to_string());
        }
    }

    detected
}

/// Directory where resumes are stored locally on the user's filesystem
pub fn get_resume_storage_dir() -> Result<PathBuf> {
    let mut dir = dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| PathBuf::from("./data"));
    dir.push("LocalATS");
    dir.push("resumes");
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create resume storage directory at {:?}", dir))?;
    Ok(dir)
}

fn get_resume_staging_dir() -> Result<PathBuf> {
    let mut dir = dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| PathBuf::from("./data"));
    dir.push("LocalATS");
    dir.push("staging");
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create staging directory at {:?}", dir))?;
    Ok(dir)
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

    for (file_path, display_name) in files {
        let id = Uuid::new_v4().to_string();
        match extract_text_from_file(&file_path) {
            Ok(raw_text) => {
                let parsed = parse_candidate_metadata(&raw_text, &display_name);
                let mut status = "ready".to_string();
                let mut duplicate_candidate_id = None;

                if let Some(ref email) = parsed.email {
                    if let Ok(Some(existing)) = db.get_candidate_by_email(email) {
                        status = "duplicate".to_string();
                        duplicate_candidate_id = Some(existing.id);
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
                    status,
                    duplicate_candidate_id,
                    error_message: None,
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
                    raw_text_len: 0,
                    status: "error".to_string(),
                    duplicate_candidate_id: None,
                    error_message: Some(err.to_string()),
                });
            }
        }
    }

    PreviewIngestResult { items, errors }
}

/// Commit reviewed resume items into SQLite, copying files into managed storage and optionally submitting to a job.
pub fn commit_reviewed_resumes(
    db: &Database,
    items: &[CommitResumeItem],
    source_override: Option<&str>,
    job_id: Option<i64>,
) -> CommitIngestResult {
    let mut created = 0usize;
    let mut updated = 0usize;
    let mut skipped = 0usize;
    let mut submitted = 0usize;
    let mut ingested = Vec::new();
    let mut errors = Vec::new();

    let source_str = source_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("bulk_sourcing")
        .to_string();

    for item in items {
        let src_path = Path::new(&item.staged_path);
        let raw_text = match extract_text_from_file(src_path) {
            Ok(t) => t,
            Err(err) => {
                errors.push(format!("{}: {}", item.file_name, err));
                continue;
            }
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
            skipped += 1;
            continue;
        }

        if was_created {
            created += 1;
        } else {
            updated += 1;
        }

        let resume = match db.add_resume(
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
    let raw_text = extract_text_from_file(file_path)?;

    // 2. Parse candidate metadata
    let parsed = parse_candidate_metadata(&raw_text, original_name);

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
