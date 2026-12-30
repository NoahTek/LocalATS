use std::fs;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};
use quick_xml::events::Event;
use quick_xml::Reader;

use super::quality::clean_extracted_text;

const MAX_XML_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_XML_BYTES: u64 = 32 * 1024 * 1024;
const MAX_HEADER_FOOTER_ENTRIES: usize = 32;
const MAX_ZIP_ENTRIES: usize = 2_000;

/// Extract clean text from a DOCX file (document body + headers/footers)
pub fn extract_text_from_docx(path: &Path) -> Result<String> {
    let file =
        fs::File::open(path).with_context(|| format!("Failed to open DOCX at {:?}", path))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("Invalid DOCX archive at {:?}", path))?;

    if archive.len() > MAX_ZIP_ENTRIES {
        anyhow::bail!(
            "DOCX archive has too many entries ({}; limit {})",
            archive.len(),
            MAX_ZIP_ENTRIES
        );
    }

    let mut has_document_xml = false;
    let mut header_footer_names: Vec<String> = Vec::new();
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            let Ok(name) = entry.name() else {
                continue;
            };
            let name = name.into_owned();
            if name == "word/document.xml" {
                has_document_xml = true;
            } else if (name.starts_with("word/header") && name.ends_with(".xml"))
                || (name.starts_with("word/footer") && name.ends_with(".xml"))
            {
                header_footer_names.push(name);
            }
        }
    }
    header_footer_names.sort();
    header_footer_names.truncate(MAX_HEADER_FOOTER_ENTRIES);

    let mut xml_names: Vec<String> =
        Vec::with_capacity(usize::from(has_document_xml) + header_footer_names.len());
    if has_document_xml {
        xml_names.push("word/document.xml".to_string());
    }
    xml_names.extend(header_footer_names);

    if xml_names.is_empty() {
        anyhow::bail!("DOCX contains no word/document.xml");
    }

    let mut total_xml_bytes = 0u64;
    let mut combined = String::new();
    for xml_name in xml_names {
        let entry = archive.by_name(&xml_name)?;
        if entry.size() > MAX_XML_BYTES {
            anyhow::bail!(
                "DOCX XML entry {} exceeds {} byte limit",
                xml_name,
                MAX_XML_BYTES
            );
        }
        let remaining = MAX_TOTAL_XML_BYTES.saturating_sub(total_xml_bytes);
        if remaining == 0 || entry.size() > remaining {
            anyhow::bail!(
                "DOCX total extracted XML exceeds {} byte limit",
                MAX_TOTAL_XML_BYTES
            );
        }
        let limit = MAX_XML_BYTES.min(remaining);
        let mut xml_bytes = Vec::with_capacity(entry.size().min(limit) as usize);
        entry.take(limit + 1).read_to_end(&mut xml_bytes)?;
        if xml_bytes.len() as u64 > MAX_XML_BYTES {
            anyhow::bail!(
                "DOCX XML entry {} exceeds {} byte limit",
                xml_name,
                MAX_XML_BYTES
            );
        }
        if xml_bytes.len() as u64 > remaining {
            anyhow::bail!(
                "DOCX total extracted XML exceeds {} byte limit",
                MAX_TOTAL_XML_BYTES
            );
        }
        total_xml_bytes += xml_bytes.len() as u64;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WordBlockKind {
    Heading,
    ListItem,
    Paragraph,
    Table,
}

#[derive(Debug)]
struct StyledSpan {
    text: String,
    bold: bool,
    italic: bool,
}

#[derive(Debug)]
struct WordParaState {
    p_depth: usize,
    in_p_pr: bool,
    heading_level: Option<u8>,
    is_list_item: bool,
    spans: Vec<StyledSpan>,
}

impl WordParaState {
    fn new(p_depth: usize) -> Self {
        Self {
            p_depth,
            in_p_pr: false,
            heading_level: None,
            is_list_item: false,
            spans: Vec::new(),
        }
    }

    fn push_text(&mut self, text: &str, bold: bool, italic: bool) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut() {
            if last.bold == bold && last.italic == italic {
                last.text.push_str(text);
                return;
            }
        }
        self.spans.push(StyledSpan {
            text: text.to_string(),
            bold,
            italic,
        });
    }

    fn push_char(&mut self, ch: char, bold: bool, italic: bool) {
        if let Some(last) = self.spans.last_mut() {
            if last.bold == bold && last.italic == italic {
                last.text.push(ch);
                return;
            }
        }
        let mut text = String::with_capacity(4);
        text.push(ch);
        self.spans.push(StyledSpan { text, bold, italic });
    }

    fn render_inline(&self) -> String {
        let mut out = String::new();
        for span in &self.spans {
            append_styled_text(&mut out, &span.text, span.bold, span.italic);
        }
        out
    }
}

#[derive(Debug)]
struct WordRunState {
    r_depth: usize,
    in_r_pr: bool,
    bold: bool,
    italic: bool,
}

#[derive(Debug, Default)]
struct WordTableState {
    rows: Vec<Vec<String>>,
    current_row: Option<Vec<String>>,
    current_cell_paras: Option<Vec<String>>,
}

fn append_styled_text(out: &mut String, text: &str, bold: bool, italic: bool) {
    if !bold && !italic {
        out.push_str(text);
        return;
    }
    let marker = match (bold, italic) {
        (true, true) => "***",
        (true, false) => "**",
        (false, true) => "*",
        (false, false) => unreachable!(),
    };
    let mut first = true;
    for seg in text.split('\n') {
        if !first {
            out.push('\n');
        }
        first = false;
        let trimmed = seg.trim();
        if trimmed.is_empty() {
            out.push_str(seg);
            continue;
        }
        let lead_len = seg.len() - seg.trim_start().len();
        let trail_start = seg.trim_end().len();
        out.push_str(&seg[..lead_len]);
        out.push_str(marker);
        out.push_str(&seg[lead_len..trail_start]);
        out.push_str(marker);
        out.push_str(&seg[trail_start..]);
    }
}

fn get_w_val_attr(e: &quick_xml::events::BytesStart<'_>) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == "val" {
            if let Ok(val) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                return Some(val.into_owned());
            }
        }
    }
    None
}

fn is_word_toggle_on(e: &quick_xml::events::BytesStart<'_>) -> bool {
    match get_w_val_attr(e) {
        Some(v) => {
            let lower = v.trim().to_ascii_lowercase();
            lower != "0" && lower != "false" && lower != "off"
        }
        None => true,
    }
}

fn parse_heading_level(val: &str) -> Option<u8> {
    let norm: String = val
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .collect::<String>()
        .to_ascii_lowercase();
    match norm.as_str() {
        "title" | "heading1" | "h1" => Some(1),
        "heading2" | "h2" => Some(2),
        "heading3" | "h3" => Some(3),
        _ => None,
    }
}

fn push_word_block(
    out: &mut String,
    prev: &mut Option<WordBlockKind>,
    kind: WordBlockKind,
    text: &str,
) {
    if text.is_empty() {
        return;
    }
    if let Some(prev_kind) = *prev {
        let needs_blank_line = matches!(kind, WordBlockKind::Table | WordBlockKind::Heading)
            || matches!(prev_kind, WordBlockKind::Table)
            || (prev_kind == WordBlockKind::ListItem && kind != WordBlockKind::ListItem);
        out.push_str(if needs_blank_line { "\n\n" } else { "\n" });
    }
    out.push_str(text);
    *prev = Some(kind);
}

fn format_gfm_table(rows: Vec<Vec<String>>) -> Option<String> {
    let non_empty_rows: Vec<Vec<String>> = rows
        .into_iter()
        .filter(|row| row.iter().any(|cell| !cell.is_empty()))
        .collect();
    let num_cols = non_empty_rows.iter().map(Vec::len).max().unwrap_or(0);
    if num_cols == 0 {
        return None;
    }

    let mut out = String::new();
    for (idx, row) in non_empty_rows.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push('|');
        for col in 0..num_cols {
            let cell = row.get(col).map(String::as_str).unwrap_or("");
            out.push(' ');
            out.push_str(cell);
            out.push(' ');
            out.push('|');
        }
        if idx == 0 {
            out.push('\n');
            out.push('|');
            for _ in 0..num_cols {
                out.push_str("---|");
            }
        }
    }
    Some(out)
}

fn apply_word_prop_tag(
    e: &quick_xml::events::BytesStart<'_>,
    local_name: &str,
    para_stack: &mut [WordParaState],
    run_stack: &mut [WordRunState],
) {
    match local_name {
        "pStyle" => {
            if let Some(para) = para_stack.last_mut().filter(|p| p.in_p_pr) {
                if let Some(val) = get_w_val_attr(e) {
                    para.heading_level = parse_heading_level(&val);
                }
            }
        }
        "numPr" => {
            if let Some(para) = para_stack.last_mut().filter(|p| p.in_p_pr) {
                para.is_list_item = true;
            }
        }
        "b" => {
            if let Some(run) = run_stack.last_mut().filter(|r| r.in_r_pr) {
                run.bold = is_word_toggle_on(e);
            }
        }
        "i" => {
            if let Some(run) = run_stack.last_mut().filter(|r| r.in_r_pr) {
                run.italic = is_word_toggle_on(e);
            }
        }
        _ => {}
    }
}

pub(super) fn extract_text_from_word_xml(xml_bytes: &[u8]) -> Result<String> {
    let mut reader = Reader::from_reader(xml_bytes);
    reader.config_mut().trim_text(false);

    let mut out = String::new();
    let mut prev_block: Option<WordBlockKind> = None;
    let mut depth = 0usize;
    let mut text_node_depth = 0usize;
    let mut table_stack: Vec<WordTableState> = Vec::new();
    let mut para_stack: Vec<WordParaState> = Vec::new();
    let mut run_stack: Vec<WordRunState> = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                let name = e.local_name();
                match name.as_ref() {
                    "tbl" => table_stack.push(WordTableState::default()),
                    "tr" => {
                        if let Some(tbl) = table_stack.last_mut() {
                            tbl.current_row = Some(Vec::new());
                        }
                    }
                    "tc" => {
                        if let Some(tbl) = table_stack.last_mut() {
                            tbl.current_cell_paras = Some(Vec::new());
                        }
                    }
                    "p" => para_stack.push(WordParaState::new(depth)),
                    "pPr" => {
                        if let Some(para) = para_stack.last_mut() {
                            if depth == para.p_depth + 1 {
                                para.in_p_pr = true;
                            }
                        }
                    }
                    "r" => run_stack.push(WordRunState {
                        r_depth: depth,
                        in_r_pr: false,
                        bold: false,
                        italic: false,
                    }),
                    "rPr" => {
                        if let Some(run) = run_stack.last_mut() {
                            if depth == run.r_depth + 1 {
                                run.in_r_pr = true;
                            }
                        }
                    }
                    "t" => text_node_depth += 1,
                    other => apply_word_prop_tag(e, other, &mut para_stack, &mut run_stack),
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    "br" | "cr" => {
                        if let Some(para) = para_stack.last_mut() {
                            para.push_char('\n', false, false);
                        } else {
                            out.push('\n');
                        }
                    }
                    "tab" => {
                        if let Some(para) = para_stack.last_mut() {
                            let ch = if table_stack.is_empty() { '\t' } else { ' ' };
                            para.push_char(ch, false, false);
                        } else {
                            out.push('\t');
                        }
                    }
                    other => apply_word_prop_tag(e, other, &mut para_stack, &mut run_stack),
                }
            }
            Ok(Event::End(ref e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    "t" => text_node_depth = text_node_depth.saturating_sub(1),
                    "rPr" => {
                        if let Some(run) = run_stack.last_mut() {
                            if depth == run.r_depth + 1 {
                                run.in_r_pr = false;
                            }
                        }
                    }
                    "r" => {
                        if let Some(run) = run_stack.last() {
                            if depth == run.r_depth {
                                run_stack.pop();
                            }
                        }
                    }
                    "pPr" => {
                        if let Some(para) = para_stack.last_mut() {
                            if depth == para.p_depth + 1 {
                                para.in_p_pr = false;
                            }
                        }
                    }
                    "p" => {
                        if let Some(para) = para_stack.pop() {
                            let inline = para.render_inline();
                            let trimmed = inline.trim();
                            if !trimmed.is_empty() {
                                if let Some(outer) = para_stack.last_mut() {
                                    if !outer.spans.is_empty() {
                                        outer.push_char(' ', false, false);
                                    }
                                    outer.push_text(trimmed, false, false);
                                } else if let Some(cell_paras) = table_stack
                                    .last_mut()
                                    .and_then(|t| t.current_cell_paras.as_mut())
                                {
                                    let single_line =
                                        trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
                                    if !single_line.is_empty() {
                                        cell_paras.push(single_line);
                                    }
                                } else if let Some(level) = para.heading_level {
                                    let prefix = match level {
                                        1 => "# ",
                                        2 => "## ",
                                        _ => "### ",
                                    };
                                    let single_line = trimmed
                                        .split('\n')
                                        .map(str::trim)
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    push_word_block(
                                        &mut out,
                                        &mut prev_block,
                                        WordBlockKind::Heading,
                                        &format!("{prefix}{single_line}"),
                                    );
                                } else if para.is_list_item {
                                    let single_line = trimmed
                                        .split('\n')
                                        .map(str::trim)
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    push_word_block(
                                        &mut out,
                                        &mut prev_block,
                                        WordBlockKind::ListItem,
                                        &format!("- {single_line}"),
                                    );
                                } else {
                                    push_word_block(
                                        &mut out,
                                        &mut prev_block,
                                        WordBlockKind::Paragraph,
                                        trimmed,
                                    );
                                }
                            }
                        }
                    }
                    "tc" => {
                        if let Some(tbl) = table_stack.last_mut() {
                            if let Some(paras) = tbl.current_cell_paras.take() {
                                let cell = paras.join(" ").replace('|', "\\|");
                                if let Some(row) = tbl.current_row.as_mut() {
                                    row.push(cell);
                                }
                            }
                        }
                    }
                    "tr" => {
                        if let Some(tbl) = table_stack.last_mut() {
                            if let Some(row) = tbl.current_row.take() {
                                if !row.is_empty() {
                                    tbl.rows.push(row);
                                }
                            }
                        }
                    }
                    "tbl" => {
                        if let Some(tbl) = table_stack.pop() {
                            if let Some(outer_cell_paras) = table_stack
                                .last_mut()
                                .and_then(|t| t.current_cell_paras.as_mut())
                            {
                                for row in tbl.rows {
                                    let line = row
                                        .into_iter()
                                        .filter(|c| !c.is_empty())
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    if !line.is_empty() {
                                        outer_cell_paras.push(line);
                                    }
                                }
                            } else if let Some(md_table) = format_gfm_table(tbl.rows) {
                                push_word_block(
                                    &mut out,
                                    &mut prev_block,
                                    WordBlockKind::Table,
                                    &md_table,
                                );
                            }
                        }
                    }
                    _ => {}
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Text(e)) => {
                if text_node_depth > 0 {
                    let text = e.xml10_content();
                    let (bold, italic) = run_stack
                        .last()
                        .map(|r| (r.bold, r.italic))
                        .unwrap_or((false, false));
                    if let Some(para) = para_stack.last_mut() {
                        para.push_text(&text, bold, italic);
                    } else {
                        out.push_str(&text);
                    }
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if text_node_depth > 0 {
                    if let Some(ch) = resolve_xml_entity(e.as_ref()) {
                        let (bold, italic) = run_stack
                            .last()
                            .map(|r| (r.bold, r.italic))
                            .unwrap_or((false, false));
                        if let Some(para) = para_stack.last_mut() {
                            para.push_char(ch, bold, italic);
                        } else {
                            out.push(ch);
                        }
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if text_node_depth > 0 {
                    let text = e.as_ref();
                    let (bold, italic) = run_stack
                        .last()
                        .map(|r| (r.bold, r.italic))
                        .unwrap_or((false, false));
                    if let Some(para) = para_stack.last_mut() {
                        para.push_text(text, bold, italic);
                    } else {
                        out.push_str(text);
                    }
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
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)
        }
        _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_xml_skips_del_text_and_tracks_nested_text_depth() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:t>Keep</w:t></w:r>
      <w:del><w:r><w:delText> Deleted</w:delText></w:r></w:del>
      <w:r><w:t> Nested<w:t>Inner</w:t>Tail</w:t></w:r>
    </w:p>
  </w:body>
</w:document>"#;

        let text = extract_text_from_word_xml(xml).unwrap();
        assert_eq!(text, "Keep NestedInnerTail");
        assert!(!text.contains("Deleted"));
    }

    #[test]
    fn extract_text_from_docx_rejects_excessive_zip_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("many_entries.docx");
        {
            let file = fs::File::create(&path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for i in 0..=MAX_ZIP_ENTRIES {
                writer.start_file(format!("junk/{i}.xml"), opts).unwrap();
            }
            writer.finish().unwrap();
        }
        let err = extract_text_from_docx(&path).unwrap_err();
        assert!(
            err.to_string().contains("too many entries"),
            "unexpected error: {err}"
        );
    }
}
