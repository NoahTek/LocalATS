use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

fn dictionary() -> &'static HashSet<&'static str> {
    static DICT: OnceLock<HashSet<&'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        include_str!("../../words.txt")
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
    let has_email_at = trimmed.contains('@');

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() < 30 {
        return false;
    }
    if !has_email_at && (trimmed.len() < 300 || words.len() < 45) {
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
    if !has_email_at {
        if total_alpha < 25 || total_lower < 20 {
            return false;
        }
        if (valid_alpha as f64 / total_alpha as f64) < 0.75 {
            return false;
        }
    }

    let lower_text = trimmed.to_ascii_lowercase();
    let re_bad_coi_tld = re!(r"@[a-z0-9._-]+\.coi\b");
    if lower_text.contains("@giail.")
        || lower_text.contains("@yaho.coi")
        || re_bad_coi_tld.is_match(&lower_text)
    {
        return false;
    }

    true
}

pub(super) fn clean_extracted_text(text: &str) -> String {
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
            let left = line[..m.start()]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let right = line[m.end()..]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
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

pub(in crate::services::resume) fn has_usable_resume_text(text: &str) -> bool {
    let visible: usize = text.chars().filter(|c| !c.is_whitespace()).count();
    if visible < 60 {
        return false;
    }
    let alnum: usize = text.chars().filter(|c| c.is_alphanumeric()).count();
    alnum >= 40 && (alnum * 100 / visible) >= 50
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_digital_text_without_email_passes_when_metrics_are_strong() {
        let clean_no_email = "\
Objectives To be an asset to the organization through continuous learning and hard work in \
financial markets, equity research, and portfolio management. \
Objectives To be an asset to the organization through continuous learning and hard work in \
financial markets, equity research, and portfolio management. \
Objectives To be an asset to the organization through continuous learning and hard work in \
financial markets, equity research, and portfolio management.";
        assert!(is_text_quality_sufficient(clean_no_email));
    }

    #[test]
    fn garbled_text_without_email_still_fails() {
        let garbled = "xqzwk jvbnm plkjh qwert yuiop asdfg hjklz xcvbn mnbvc lkjhg fdsap oiuyt rewqz \
                       xqzwk jvbnm plkjh qwert yuiop asdfg hjklz xcvbn mnbvc lkjhg fdsap oiuyt rewqz \
                       xqzwk jvbnm plkjh qwert yuiop asdfg hjklz xcvbn mnbvc lkjhg fdsap oiuyt rewqz";
        assert!(!is_text_quality_sufficient(garbled));
    }

    #[test]
    fn coi_word_like_coin_does_not_trigger_ocr_fallback_but_bad_tld_does() {
        let valid_with_coin = "\
Objectives To be an asset to the organization through continuous learning and hard work in \
financial markets, equity research, and portfolio management. \
Objectives To be an asset to the organization through continuous learning and hard work in \
financial markets, equity research, and portfolio management. \
Also experience with digital coin projects. Contact: alice@example.com";
        assert!(is_text_quality_sufficient(valid_with_coin));

        let bad_tld = "\
Objectives To be an asset to the organization through continuous learning and hard work in \
financial markets, equity research, and portfolio management. \
Objectives To be an asset to the organization through continuous learning and hard work in \
financial markets, equity research, and portfolio management. \
Contact: alice@gmail.coi";
        assert!(!is_text_quality_sufficient(bad_tld));
    }
}
