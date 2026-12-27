use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result};
use regex::Regex;

use super::docx::extract_text_from_docx;
use super::quality::clean_extracted_text;

/// Detected format of a `.doc` (or disguised) document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DocKind {
    DocxZip,
    Html,
    Ole2,
    Rtf,
    Unknown,
}

/// Classify a document's format from its leading bytes.
pub(super) fn classify_doc_bytes(bytes: &[u8]) -> DocKind {
    if bytes.starts_with(b"PK\x03\x04") {
        return DocKind::DocxZip;
    }
    if bytes.starts_with(b"\xD0\xCF\x11\xE0") {
        return DocKind::Ole2;
    }

    let trimmed = trim_bom_and_ascii_ws(bytes);
    if trimmed.starts_with(b"{\\rtf") {
        return DocKind::Rtf;
    }

    let preview_len = trimmed.len().min(1024);
    let preview = String::from_utf8_lossy(&trimmed[..preview_len]).to_lowercase();
    if preview.contains("<!doctype html")
        || preview.contains("<html")
        || preview.contains("<head")
        || preview.contains("<body")
    {
        return DocKind::Html;
    }

    DocKind::Unknown
}

fn trim_bom_and_ascii_ws(mut bytes: &[u8]) -> &[u8] {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        bytes = rest;
    }
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

/// Sniff the format of a file by reading its leading bytes.
pub(super) fn sniff_doc_kind(path: &Path) -> std::io::Result<DocKind> {
    let mut file = fs::File::open(path)?;
    let mut buf = [0u8; 1024];
    let mut total = 0;
    while total < buf.len() {
        let n = file.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(classify_doc_bytes(&buf[..total]))
}

const MAX_DOC_FILE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_OLE2_STREAM_BYTES: u64 = 25 * 1024 * 1024;

fn read_file_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    let file =
        fs::File::open(path).with_context(|| format!("Failed to open DOC file at {:?}", path))?;
    let mut bytes = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("Failed to read DOC file at {:?}", path))?;
    if bytes.len() as u64 > max_bytes {
        anyhow::bail!("DOC file exceeds {} byte limit at {:?}", max_bytes, path);
    }
    Ok(bytes)
}

fn read_stream_bounded<R: Read>(stream: R, max_bytes: u64, name: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("Failed to read OLE2 stream {name}"))?;
    if bytes.len() as u64 > max_bytes {
        anyhow::bail!("OLE2 stream {name} exceeds {} byte limit", max_bytes);
    }
    Ok(bytes)
}

/// Extract text from a `.doc` or `.rtf` file using an optional pre-converted `.docx` path.
pub(super) fn extract_text_from_doc_with_converted(
    path: &Path,
    kind: DocKind,
    converted_docx: Option<&Path>,
) -> Result<String> {
    if let Some(docx_path) = converted_docx {
        if let Ok(text) = extract_text_from_docx(docx_path) {
            if !text.trim().is_empty() {
                return Ok(text);
            }
        }
    }

    match kind {
        DocKind::Ole2 => {
            let bytes = read_file_bounded(path, MAX_DOC_FILE_BYTES)?;
            extract_text_from_ole2_doc(&bytes)
        }
        DocKind::Rtf => anyhow::bail!("Failed to convert RTF file to DOCX at {:?}", path),
        DocKind::Html | DocKind::DocxZip | DocKind::Unknown => {
            anyhow::bail!(
                "Unsupported DOC/RTF conversion kind {:?} at {:?}",
                kind,
                path
            )
        }
    }
}

/// Extract clean text from a legacy `.doc` file (handles HTML-disguised .doc, DOCX-in-.doc, OLE2 binary .doc, and RTF)
pub fn extract_text_from_doc(path: &Path) -> Result<String> {
    let bytes = read_file_bounded(path, MAX_DOC_FILE_BYTES)?;

    match classify_doc_bytes(&bytes) {
        DocKind::Html => {
            let html = String::from_utf8_lossy(&bytes);
            Ok(clean_extracted_text(&html_to_markdown(&html)))
        }
        DocKind::DocxZip => extract_text_from_docx(path),
        DocKind::Ole2 => {
            if let Ok(converted) = super::doc_convert::convert_doc_to_docx(path, DocKind::Ole2) {
                if let Ok(text) = extract_text_from_docx(&converted.path) {
                    if !text.trim().is_empty() {
                        return Ok(text);
                    }
                }
            }
            extract_text_from_ole2_doc(&bytes)
        }
        DocKind::Rtf => {
            let converted = super::doc_convert::convert_doc_to_docx(path, DocKind::Rtf)?;
            extract_text_from_docx(&converted.path)
        }
        DocKind::Unknown => {
            anyhow::bail!("Unsupported or unrecognized DOC/RTF format at {:?}", path)
        }
    }
}

#[cfg(test)]
pub(super) fn looks_like_html(bytes: &[u8]) -> bool {
    classify_doc_bytes(bytes) == DocKind::Html
}

/// Convert HTML (including Word-exported HTML) into clean Markdown text.
pub(super) fn html_to_markdown(html: &str) -> String {
    let s = html.replace("\r\n", "\n").replace('\r', "\n");

    // 1. Strip Word conditional comments, regular HTML comments, and non-text blocks.
    let re_cond_comment = re!(r"(?is)<!--\[if[^\]]*\]>.*?<!\[endif\]-->");
    let re_comment = re!(r"(?s)<!--.*?-->");
    let re_non_text = re!(
        r"(?is)<head\b[^>]*>.*?</head>|<style\b[^>]*>.*?</style>|<script\b[^>]*>.*?</script>|<noscript\b[^>]*>.*?</noscript>|<title\b[^>]*>.*?</title>|<xml\b[^>]*>.*?</xml>"
    );
    let s = re_cond_comment.replace_all(&s, " ");
    let s = re_comment.replace_all(&s, " ");
    let s = re_non_text.replace_all(&s, " ");

    // 2. Convert hyperlinks: <a href="...">text</a> -> [text](url)
    let re_link =
        re!(r#"(?is)<a\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>(.*?)</a>"#);
    let re_tags = re!(r"<[^>]+>");
    let s = re_link.replace_all(&s, |caps: &regex::Captures| {
        let raw_url = caps
            .get(1)
            .or_else(|| caps.get(2))
            .or_else(|| caps.get(3))
            .map(|m| m.as_str())
            .unwrap_or("")
            .trim();
        let raw_inner = caps.get(4).map(|m| m.as_str()).unwrap_or("");
        let inner_text = re_tags.replace_all(raw_inner, " ");
        let text = collapse_inline_ws(&decode_html_entities(&inner_text));
        if text.is_empty() {
            return String::new();
        }
        let url = decode_html_entities(raw_url);
        let url = url.trim();
        let lower_url = url.to_ascii_lowercase();
        if url.is_empty()
            || url.starts_with('#')
            || lower_url.starts_with("javascript:")
            || lower_url.starts_with("data:")
            || lower_url.starts_with("vbscript:")
        {
            text
        } else {
            let escaped_url = url.replace(')', "%29");
            format!("[{text}]({escaped_url})")
        }
    });

    // 3. Convert inline emphasis before headings/blocks so headings can contain or strip them cleanly.
    let re_strong = re!(r"(?is)<(?:strong|b)\b[^>]*>(.*?)</(?:strong|b)>");
    let s = re_strong.replace_all(&s, |caps: &regex::Captures| {
        wrap_inline_marker(caps.get(1).map(|m| m.as_str()).unwrap_or(""), "**", re_tags)
    });

    let re_em = re!(r"(?is)<(?:em|i)\b[^>]*>(.*?)</(?:em|i)>");
    let s = re_em.replace_all(&s, |caps: &regex::Captures| {
        wrap_inline_marker(caps.get(1).map(|m| m.as_str()).unwrap_or(""), "*", re_tags)
    });

    // 4. Convert headings <h1>..<h6> -> `# `..`### `
    let re_heading = re!(r"(?is)<h([1-6])\b[^>]*>(.*?)</h[1-6]>");
    let s = re_heading.replace_all(&s, |caps: &regex::Captures| {
        let level: usize = caps
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(1)
            .clamp(1, 3);
        let inner = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let stripped = re_tags.replace_all(inner, " ");
        let text = collapse_inline_ws(&stripped);
        if text.is_empty() {
            "\n".to_string()
        } else {
            format!("\n\n{} {}\n\n", "#".repeat(level), text)
        }
    });

    // 5. Line breaks, lists, table cells, and block boundaries.
    let re_br = re!(r"(?is)<br\s*/?>");
    let re_li_open = re!(r"(?is)<li\b[^>]*>");
    let re_li_close = re!(r"(?is)</li>");
    let re_td_last = re!(r"(?is)</t[dh]>\s*</tr>");
    let re_td_close = re!(r"(?is)</t[dh]>");
    let re_block_nl = re!(r"(?is)</(?:tr|div)>");
    let re_block_para = re!(r"(?is)</(?:p|table|ul|ol|blockquote|section|article)>");

    let s = re_br.replace_all(&s, "\n");
    let s = re_li_open.replace_all(&s, "\n- ");
    let s = re_li_close.replace_all(&s, "\n");
    let s = re_td_last.replace_all(&s, "\n");
    let s = re_td_close.replace_all(&s, " | ");
    let s = re_block_nl.replace_all(&s, "\n");
    let s = re_block_para.replace_all(&s, "\n\n");

    // 6. Strip all remaining HTML tags.
    let s = re_tags.replace_all(&s, " ");

    // 7. Decode HTML entities.
    let s = decode_html_entities(&s);

    // 8. Normalize horizontal whitespace per line and collapse excessive blank lines.
    let mut lines = Vec::new();
    let mut empty_run = 0usize;
    for raw_line in s.lines() {
        let collapsed = collapse_inline_ws(raw_line);
        if collapsed.is_empty() {
            empty_run += 1;
            if empty_run <= 1 && !lines.is_empty() {
                lines.push(String::new());
            }
        } else {
            empty_run = 0;
            lines.push(collapsed);
        }
    }

    lines.join("\n").trim().to_string()
}

fn wrap_inline_marker(inner: &str, marker: &str, re_tags: &Regex) -> String {
    let lead = &inner[..inner.len() - inner.trim_start().len()];
    let trail = &inner[inner.trim_end().len()..];
    let stripped = re_tags.replace_all(inner, " ");
    let core = collapse_inline_ws(&stripped);
    if core.is_empty() {
        if lead.is_empty() && trail.is_empty() {
            String::new()
        } else {
            " ".to_string()
        }
    } else {
        format!("{lead}{marker}{core}{marker}{trail}")
    }
}

fn collapse_inline_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_html_entities(s: &str) -> String {
    let re_entity = re!(r"&(?:#(\d+)|#[xX]([0-9a-fA-F]+)|([a-zA-Z]+));");
    re_entity
        .replace_all(s, |caps: &regex::Captures| {
            if let Some(dec) = caps.get(1) {
                if let Some(ch) = dec.as_str().parse::<u32>().ok().and_then(char::from_u32) {
                    return ch.to_string();
                }
            } else if let Some(hex) = caps.get(2) {
                if let Some(ch) = u32::from_str_radix(hex.as_str(), 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    return ch.to_string();
                }
            } else if let Some(name) = caps.get(3) {
                let decoded = match name.as_str() {
                    "nbsp" => Some(" "),
                    "amp" => Some("&"),
                    "lt" => Some("<"),
                    "gt" => Some(">"),
                    "quot" => Some("\""),
                    "apos" => Some("'"),
                    "ndash" => Some("–"),
                    "mdash" => Some("—"),
                    "bull" => Some("•"),
                    "hellip" => Some("…"),
                    "lsquo" => Some("‘"),
                    "rsquo" => Some("’"),
                    "ldquo" => Some("“"),
                    "rdquo" => Some("”"),
                    "copy" => Some("©"),
                    "reg" => Some("®"),
                    "trade" => Some("™"),
                    _ => None,
                };
                if let Some(val) = decoded {
                    return val.to_string();
                }
            }
            caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string()
        })
        .into_owned()
}

fn extract_text_from_ole2_doc(bytes: &[u8]) -> Result<String> {
    let cursor = Cursor::new(bytes);
    let mut comp =
        cfb::CompoundFile::open(cursor).context("Failed to parse OLE2 Compound Document (.doc)")?;

    let word_doc_stream = comp
        .open_stream("WordDocument")
        .context("Missing WordDocument stream in .doc")?;
    let word_doc = read_stream_bounded(word_doc_stream, MAX_OLE2_STREAM_BYTES, "WordDocument")?;

    if word_doc.len() < 0x200 {
        anyhow::bail!("WordDocument stream too small to be a valid .doc");
    }

    let read_u16 = |buf: &[u8], off: usize| -> Option<u16> {
        buf.get(off..off + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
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
        if let Ok(stream) = comp.open_stream(table_name) {
            if let Ok(table_stream) = read_stream_bounded(stream, MAX_OLE2_STREAM_BYTES, table_name)
            {
                if let Some(clx_end) = fc_clx.checked_add(lcb_clx) {
                    if clx_end <= table_stream.len() {
                        if let Some(parsed) =
                            parse_msdoc_clx(&word_doc, &table_stream[fc_clx..clx_end], ccp_text)
                        {
                            if !parsed.trim().is_empty() {
                                return Ok(clean_extracted_text(&parsed));
                            }
                        }
                    }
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
    parse_msdoc_clx_bounded(word_doc, clx, ccp_text, MAX_OLE2_STREAM_BYTES as usize)
}

fn parse_msdoc_clx_bounded(
    word_doc: &[u8],
    clx: &[u8],
    ccp_text: usize,
    max_bytes: usize,
) -> Option<String> {
    let mut pos = 0;
    // Skip any Prc (clxt == 0x01) records
    while pos < clx.len() && clx[pos] == 0x01 {
        if pos + 3 > clx.len() {
            return None;
        }
        let cb_grpprl = u16::from_le_bytes([clx[pos + 1], clx[pos + 2]]) as usize;
        pos = pos.checked_add(3)?.checked_add(cb_grpprl)?;
    }

    // Expect Pcdt (clxt == 0x02)
    if pos + 5 > clx.len() || clx[pos] != 0x02 {
        return None;
    }
    let lcb = u32::from_le_bytes([clx[pos + 1], clx[pos + 2], clx[pos + 3], clx[pos + 4]]) as usize;
    pos += 5;
    let pcd_end = pos.checked_add(lcb)?;
    if pcd_end > clx.len() || lcb < 4 {
        return None;
    }
    let plc_pcd = &clx[pos..pcd_end];
    // PlcPcd: (n + 1) * 4 bytes of CP + n * 8 bytes of PCD => lcb = 4 + 12*n
    if !(lcb - 4).is_multiple_of(12) {
        return None;
    }
    let n = (lcb - 4) / 12;
    let mut out = String::new();

    for i in 0..n {
        if out.len() >= max_bytes {
            break;
        }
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
            let end_off = byte_off.saturating_add(char_count).min(word_doc.len());
            if byte_off < word_doc.len() {
                for &b in &word_doc[byte_off..end_off] {
                    let ch = cp1252_char(b);
                    if out.len().saturating_add(ch.len_utf8()) > max_bytes {
                        break;
                    }
                    out.push(ch);
                }
            }
        } else {
            let byte_off = fc_val;
            let end_off = byte_off
                .saturating_add(char_count.saturating_mul(2))
                .min(word_doc.len());
            if byte_off.saturating_add(1) < word_doc.len() {
                let u16_iter = word_doc[byte_off..end_off]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes([c[0], c[1]]));
                for ch in std::char::decode_utf16(u16_iter).map(|r| r.unwrap_or('\u{FFFD}')) {
                    if out.len().saturating_add(ch.len_utf8()) > max_bytes {
                        break;
                    }
                    out.push(ch);
                }
            }
        }
    }

    // Normalize MS-DOC special characters (\r -> \n, \x07 table cell -> \t, \x0B soft break -> \n)
    let normalized = out.replace(['\r', '\x0B'], "\n").replace('\x07', "\t");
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn classify_doc_bytes_variants() {
        assert_eq!(classify_doc_bytes(b"PK\x03\x04rest"), DocKind::DocxZip);
        assert_eq!(
            classify_doc_bytes(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"),
            DocKind::Ole2
        );
        assert_eq!(classify_doc_bytes(b"{\\rtf1\\ansi hello}"), DocKind::Rtf);
        assert_eq!(
            classify_doc_bytes(b"\xEF\xBB\xBF  <!DOCTYPE html><html>"),
            DocKind::Html
        );
        assert_eq!(
            classify_doc_bytes(b"<html><body>Hi</body></html>"),
            DocKind::Html
        );
        assert_eq!(classify_doc_bytes(b"plain text file"), DocKind::Unknown);

        assert!(looks_like_html(b"<html><head></head></html>"));
        assert!(!looks_like_html(b"PK\x03\x04"));
        assert!(!looks_like_html(b"{\\rtf1}"));
    }

    #[test]
    fn sniff_doc_kind_reads_file_header() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("localats_sniff_test_{}.doc", std::process::id()));
        {
            let mut f = fs::File::create(&path).unwrap();
            f.write_all(b"  <html><body>Resume</body></html>").unwrap();
        }
        let kind = sniff_doc_kind(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(kind, DocKind::Html);
    }

    #[test]
    fn html_to_markdown_strips_noise_and_converts_structure() {
        let html = r#"
        <!DOCTYPE html>
        <html>
        <head>
            <title>Resume Title</title>
            <style>body { font-family: Arial; }</style>
            <script>console.log("ignore");</script>
        </head>
        <body>
            <!--[if gte mso 9]><xml><w:WordDocument></w:WordDocument></xml><![endif]-->
            <noscript>Enable JS</noscript>
            <xml><custom>data</custom></xml>
            <h1>Jane Doe</h1>
            <h2>Experience</h2>
            <h4>Details</h4>
            <p><strong> Senior </strong> <b></b> <em>Rust</em> &amp; <i>Go</i> developer.<br/>Line 2</p>
            <ul>
                <li>Built <a href="https://example.com/a?x=1&amp;y=2">Awesome App</a></li>
                <li>Led team</li>
            </ul>
            <table>
                <tr><th>Role</th><th>Years</th></tr>
                <tr><td>Engineer</td><td>5</td></tr>
            </table>
            <p>Entities: &nbsp;&lt;tag&gt; &quot;hi&quot; &apos;there&apos; &#39;ok&#39; &#123; &#x41;</p>
        </body>
        </html>
        "#;

        let md = html_to_markdown(html);
        assert!(!md.contains("Resume Title"));
        assert!(!md.contains("font-family"));
        assert!(!md.contains("console.log"));
        assert!(!md.contains("WordDocument"));
        assert!(!md.contains("Enable JS"));
        assert!(!md.contains("custom"));

        assert!(md.contains("# Jane Doe"));
        assert!(md.contains("## Experience"));
        assert!(md.contains("### Details"));
        assert!(md.contains("**Senior** *Rust* & *Go* developer.\nLine 2"));
        assert!(!md.contains("****"));
        assert!(md.contains("- Built [Awesome App](https://example.com/a?x=1&y=2)"));
        assert!(md.contains("- Led team"));
        assert!(md.contains("Role | Years"));
        assert!(md.contains("Engineer | 5"));
        assert!(md.contains("Entities: <tag> \"hi\" 'there' 'ok' { A"));
    }

    #[test]
    fn html_to_markdown_handles_adversarial_links() {
        let html = r##"
        <p>
            <a href="javascript:alert(1)">Click JS</a>
            <a href="  JaVaScRiPt:alert(2)">Click Mixed JS</a>
            <a href="data:text/html,<script>alert(3)</script>">Click Data</a>
            <a href="  DaTa:text/plain,hello">Click Mixed Data</a>
            <a href="vbscript:msgbox(4)">Click VB</a>
            <a href="  VbScRiPt:msgbox(5)">Click Mixed VB</a>
            <a href="#section">Anchor</a>
            <a href="https://example.com/path(with)parens">Parens Link</a>
            <a href="https://example.com/ok">Safe Link</a>
        </p>
        "##;

        let md = html_to_markdown(html);
        let lower = md.to_ascii_lowercase();
        assert!(!lower.contains("javascript:"));
        assert!(!lower.contains("data:text/html"));
        assert!(!lower.contains("data:text/plain"));
        assert!(!lower.contains("vbscript:"));
        assert!(md.contains("Click JS"));
        assert!(md.contains("Click Mixed JS"));
        assert!(md.contains("Click Data"));
        assert!(md.contains("Click Mixed Data"));
        assert!(md.contains("Click VB"));
        assert!(md.contains("Click Mixed VB"));
        assert!(md.contains("Anchor"));
        assert!(!md.contains("](#section)"));
        assert!(md.contains("[Parens Link](https://example.com/path(with%29parens)"));
        assert!(md.contains("[Safe Link](https://example.com/ok)"));
    }

    fn write_minimal_docx(path: &Path, body_text: &str) {
        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("word/document.xml", options).unwrap();
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>{body_text}</w:t></w:r></w:p>
  </w:body>
</w:document>"#
        );
        zip.write_all(xml.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn extract_text_from_doc_with_converted_none_rtf_returns_err() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("localats_rtf_none_{}.rtf", std::process::id()));
        fs::write(&path, br"{\rtf1\ansi Hello RTF}").unwrap();

        let res = extract_text_from_doc_with_converted(&path, DocKind::Rtf, None);
        let _ = fs::remove_file(&path);
        assert!(res.is_err());
    }

    #[test]
    fn extract_text_from_doc_with_converted_none_ole2_falls_back_to_ole2() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("localats_ole2_none_{}.doc", std::process::id()));
        let mut bytes = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
        bytes.extend_from_slice(b"Jane Doe Senior Rust Engineer Experience");
        fs::write(&path, &bytes).unwrap();

        let err = extract_text_from_doc_with_converted(&path, DocKind::Ole2, None).unwrap_err();
        let _ = fs::remove_file(&path);
        assert!(
            err.to_string()
                .contains("Failed to parse OLE2 Compound Document"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn extract_text_from_doc_with_converted_some_valid_docx_extracts_markdown() {
        let dir = std::env::temp_dir();
        let doc_path = dir.join(format!("localats_doc_src_{}.doc", std::process::id()));
        let docx_path = dir.join(format!("localats_doc_conv_{}.docx", std::process::id()));
        fs::write(&doc_path, b"dummy").unwrap();
        write_minimal_docx(&docx_path, "Converted Resume");

        let text = extract_text_from_doc_with_converted(&doc_path, DocKind::Ole2, Some(&docx_path))
            .unwrap();
        let _ = fs::remove_file(&doc_path);
        let _ = fs::remove_file(&docx_path);
        assert_eq!(text, "# Converted Resume");
    }

    #[test]
    fn parse_msdoc_clx_bounded_caps_overlapping_pieces() {
        let word_doc = vec![b'A'; 64];
        // Build a Pcdt with 10 overlapping compressed pieces each pointing at offset 0..64.
        let n = 10u32;
        let lcb = 4 + 12 * n;
        let mut clx = Vec::new();
        clx.push(0x02); // Pcdt
        clx.extend_from_slice(&lcb.to_le_bytes());
        for i in 0..=n {
            clx.extend_from_slice(&(i * 64).to_le_bytes());
        }
        for _ in 0..n {
            clx.extend_from_slice(&[0u8; 2]); // flags
            let fc_raw: u32 = 0x4000_0000; // fCompressed = 1, offset = 0
            clx.extend_from_slice(&fc_raw.to_le_bytes());
            clx.extend_from_slice(&[0u8; 2]); // prm
        }

        let max_bytes = 128;
        let out = parse_msdoc_clx_bounded(&word_doc, &clx, (n * 64) as usize, max_bytes).unwrap();
        assert!(
            out.len() <= max_bytes,
            "expected output len <= {max_bytes}, got {}",
            out.len()
        );
        assert_eq!(out.len(), max_bytes);
    }
}
