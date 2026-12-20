use regex::Regex;
use std::sync::OnceLock;

fn normalize_email_domain(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    let Some(at_idx) = lower.rfind('@') else {
        return lower;
    };
    let domain = &lower[at_idx + 1..];
    let fixed_domain = match domain {
        "giail.coi" | "gmail.coi" | "gmaii.com" | "gamil.com" | "gmial.com" => "gmail.com",
        "yaho.com" | "yaho.coi" | "yahooo.com" => "yahoo.com",
        "hotmial.com" => "hotmail.com",
        _ => return lower,
    };
    format!("{}{}", &lower[..=at_idx], fixed_domain)
}

fn is_placeholder_or_asset_email(cand: &str) -> bool {
    cand.ends_with(".png")
        || cand.ends_with(".jpg")
        || cand == "user@example.com"
        || cand == "yourname@email.com"
}

pub(super) fn extract_email(text: &str) -> Option<String> {
    let email_re = re!(r"(?i)[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}");
    for m in email_re.find_iter(text) {
        let cand = m.as_str().to_lowercase();
        if is_placeholder_or_asset_email(&cand) {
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
                if !is_placeholder_or_asset_email(&cand) {
                    return Some(normalize_email_domain(&cand));
                }
            }
        }
    }

    None
}

pub(super) fn extract_phone(text: &str) -> Option<String> {
    // Only inspect top 1200 characters; never cross newlines ([ \t().-], not \s) per OpenATS contacts.ts
    let top_end = text
        .char_indices()
        .nth(1200)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let top_slice = &text[..top_end];

    let phone_re = re!(r"(?:\+|00)?\d[\d \t().-]{7,20}\d");
    let spaced_digits_re = re!(r"(?:\d[ \t]+){5,}\d");

    let mut pos = 0;
    while pos < top_slice.len() {
        let Some(cap) = phone_re.find(&top_slice[pos..]) else {
            break;
        };
        let cap_start = pos + cap.start();
        let cap_end = pos + cap.end();
        let raw_match = cap.as_str();

        let mut candidate = raw_match.trim().to_string();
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
            return Some(candidate);
        }

        // If a match has >15 digits and contains separators (e.g., PIN + phone "392011 7096675217"),
        // advance past the leading token and re-scan so the embedded phone number is not swallowed.
        if digits.len() > 15 {
            if let Some((sep_idx, sep_ch)) = raw_match
                .char_indices()
                .find(|(_, c)| c.is_ascii_whitespace() || matches!(c, '.' | '-' | '(' | ')'))
            {
                pos = cap_start + sep_idx + sep_ch.len_utf8();
                continue;
            }
        }

        pos = cap_end;
    }
    None
}

pub(super) fn extract_linkedin(text: &str) -> Option<String> {
    let linkedin_re = re!(r"(?i)(?:https?://)?(?:www\.)?linkedin\.com/in/([a-zA-Z0-9_-]+)");
    let cap = linkedin_re.captures(text)?;
    let id = cap.get(1)?.as_str();
    Some(format!("https://linkedin.com/in/{}", id))
}
