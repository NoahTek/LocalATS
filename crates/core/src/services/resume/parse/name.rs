use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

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

pub(super) fn to_title_case(s: &str) -> String {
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

pub(super) fn clean_candidate_name_line(raw: &str) -> String {
    let mut s = raw
        .trim_start_matches(['#', '*', '"', '\'', ' ', '\t'])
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
    if let Some(http_idx) = super::find_ascii_ci(&s, "http") {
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
        if let Some(idx) = super::find_ascii_ci(&s, kw) {
            s.truncate(idx);
        }
    }

    let dot_leading = re!(r"\b([a-zA-Z])\.([a-zA-Z]{2,})\b");
    let dot_trailing = re!(r"\b([a-zA-Z]{2,})\.([a-zA-Z])\b");
    let s = dot_leading.replace_all(&s, "$1. $2");
    let s = dot_trailing.replace_all(&s, "$1 $2.");

    let mut valid_words = Vec::new();
    let raw_words: Vec<&str> = s.split_whitespace().collect();
    for (i, w) in raw_words.iter().enumerate() {
        if w.chars().any(|c| c.is_ascii_digit()) {
            break;
        }
        if w.len() == 1
            && raw_words
                .get(i + 1)
                .is_some_and(|n| n.chars().any(|c| c.is_ascii_digit()))
        {
            break;
        }
        let cleaned: String = w
            .chars()
            .filter(|c| c.is_alphabetic() || *c == '.' || *c == '-')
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
            "no" | "flat"
                | "plot"
                | "door"
                | "street"
                | "road"
                | "nagar"
                | "sector"
                | "current"
                | "designation"
                | "location"
                | "financial"
                | "adviser"
                | "advisor"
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
        if DISALLOWED_NAME_WORDS.contains(&lw.as_str())
            || matches!(
                lw.as_str(),
                "and"
                    | "or"
                    | "for"
                    | "with"
                    | "resources"
                    | "profits"
                    | "profit"
                    | "maximum"
                    | "growth"
                    | "organization"
            )
        {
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
    if let Some(rest) = s
        .strip_prefix("Naukri_")
        .or_else(|| s.strip_prefix("naukri_"))
    {
        s = rest.to_string();
    }
    let re_brackets = re!(r"\[.*?\]");
    let re_camel = re!(r"([a-z])([A-Z])");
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

pub(super) fn extract_name(text: &str, file_name: &str) -> (String, String) {
    let name_prefix_re = re!(r"(?i)^\s*(?:name|candidate\s*name)\s*[:\-]\s*([^\n\r,;]{2,40})");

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
                            && fn_tokens
                                .iter()
                                .any(|t| t.eq_ignore_ascii_case(&next_clean))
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
