use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result};
use regex::Regex;

use super::docx::extract_text_from_docx;
use super::quality::clean_extracted_text;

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

pub(super) fn looks_like_html(bytes: &[u8]) -> bool {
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
