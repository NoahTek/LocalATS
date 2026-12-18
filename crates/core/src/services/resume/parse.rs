use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

use super::ParsedResume;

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
    let plain = crate::services::resume::strip_markdown(raw_text);
    let sections = super::segment_resume(&plain);
    let email = extract_email(&plain);
    let phone = extract_phone(raw_text);
    let linkedin_url = extract_linkedin(raw_text);
    let (first_name, last_name) = extract_name(&plain, file_name);
    let (mut current_title, mut current_company) = extract_experience_headline(&plain, &sections);
    let location = super::LocationDatabase::global().find_location(
        &plain,
        &sections,
        &first_name,
        &last_name,
    );
    let educations =
        super::EducationDatabase::global().extract_educations(&plain, &sections);
    let (experiences, total_experience_years) =
        super::extract_experience_timeline(&plain, file_name, &sections);
    if let Some(first_exp) = experiences.first() {
        if current_title.is_none() {
            current_title = first_exp.title.clone();
        }
        if current_company.is_none() {
            current_company = first_exp.company.clone();
        }
    }
    let additional_links = super::extract_links(&plain, &sections);
    let certifications = super::extract_certifications(&plain, &sections, custom_aliases);
    let languages = super::extract_languages(&plain, &sections);
    let tags = crate::services::skills::SkillTaxonomy::global()
        .extract_skills_with_aliases(&plain, custom_aliases);

    let mut parsed = ParsedResume {
        first_name,
        last_name,
        email,
        phone,
        linkedin_url,
        current_title,
        current_company,
        location,
        educations,
        experiences,
        total_experience_years,
        additional_links,
        certifications,
        languages,
        audit_flags: Vec::new(),
        tags,
        raw_text: raw_text.to_string(),
    };
    parsed.audit_flags = super::audit_parsed_resume(&parsed);
    parsed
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
    let email_re = re!(r"(?i)[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}");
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

fn extract_linkedin(text: &str) -> Option<String> {
    let linkedin_re = re!(r"(?i)(?:https?://)?(?:www\.)?linkedin\.com/in/([a-zA-Z0-9_-]+)");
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
    if let Some(rest) = s.strip_prefix("Naukri_").or_else(|| s.strip_prefix("naukri_")) {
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

fn extract_name(text: &str, file_name: &str) -> (String, String) {
    let name_prefix_re =
        re!(r"(?i)^\s*(?:name|candidate\s*name)\s*[:\-]\s*([^\n\r,;]{2,40})");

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

fn extract_experience_headline(
    text: &str,
    sections: &super::ResumeSections,
) -> (Option<String>, Option<String>) {
    let (mut found_title, mut found_company) = extract_experience_headline_raw(text, sections);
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
            .filter(|t| {
                !t.is_empty() && !t.eq_ignore_ascii_case("working") && !is_duration_sentence(t)
            }),
        found_company
            .map(|c| strip_trailing_company_location(&clean_headline_field(&c)))
            .filter(|c| !c.is_empty()),
    )
}

fn is_duration_sentence(s: &str) -> bool {
    let lower = s.to_lowercase();
    if lower.contains("experience in ") {
        return true;
    }
    let has_digit = lower.chars().any(|c| c.is_ascii_digit());
    let has_unit = lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| matches!(w, "year" | "years" | "yr" | "yrs" | "month" | "months"));
    has_digit && has_unit
}

fn strip_trailing_company_location(company: &str) -> String {
    let loc_db = super::LocationDatabase::global();
    let mut parts: Vec<&str> = company.split(',').map(str::trim).collect();
    while parts.len() > 1 {
        let last = parts.last().copied().unwrap_or("");
        let has_loc = last
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.eq_ignore_ascii_case("india") || loc_db.is_location_token(w));
        if has_loc {
            parts.pop();
        } else {
            break;
        }
    }
    parts.join(", ").trim().to_string()
}

fn extract_experience_headline_raw(
    text: &str,
    sections: &super::ResumeSections,
) -> (Option<String>, Option<String>) {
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
    let exp_lines: Vec<String> = sections.experience.iter().take(8).cloned().collect();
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

pub(super) fn clean_headline_field(s: &str) -> String {
    // Strip stray Markdown emphasis/code markers and collapse all whitespace (tabs, NBSP, multiple spaces)
    let stripped: String = s
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '`'))
        .collect();
    let mut out = stripped.split_whitespace().collect::<Vec<_>>().join(" ");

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
    out.trim_end_matches([':', '-', '–', '—'])
        .trim()
        .to_string()
}

pub(super) fn strip_trailing_date_range(s: &str) -> String {
    // Strip trailing "(Aug 2016 - Aug 2017)" or "- Jan 2019 to Present"
    let mut out = s.trim().to_string();
    if let Some(idx) = out.rfind('(') {
        let tail = &out[idx..];
        if looks_like_date_range(tail) {
            out = out[..idx].trim().to_string();
        }
    }
    out.trim_end_matches(['-', '|', '–', '—', ','])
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

fn find_ascii_ci(haystack: &str, needle_lower: &str) -> Option<usize> {
    let n_bytes = needle_lower.as_bytes();
    if n_bytes.is_empty() || haystack.len() < n_bytes.len() {
        return None;
    }
    haystack.char_indices().find_map(|(idx, _)| {
        let rest = &haystack.as_bytes()[idx..];
        if rest.len() >= n_bytes.len() && rest[..n_bytes.len()].eq_ignore_ascii_case(n_bytes) {
            Some(idx)
        } else {
            None
        }
    })
}

pub(super) fn split_title_at_company(s: &str) -> Option<(String, String)> {
    for sep in [" at ", " @ "] {
        if let Some(idx) = find_ascii_ci(s, sep) {
            let left = s[..idx].trim().to_string();
            let right = s[idx + sep.len()..].trim().to_string();
            if !left.is_empty() && !right.is_empty() && left.len() <= 60 && right.len() <= 60 {
                return Some((left, right));
            }
        }
    }
    None
}

pub(super) fn looks_like_company(s: &str) -> bool {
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

pub(super) fn looks_like_title(s: &str) -> bool {
    if is_duration_sentence(s) {
        return false;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_phone_does_not_swallow_after_pin_code() {
        let text = "Address: Ahmedabad 392011 7096675217\nEmail: test@example.com";
        assert_eq!(extract_phone(text).as_deref(), Some("7096675217"));
    }

    #[test]
    fn extract_phone_handles_standard_and_spaced_formats() {
        assert_eq!(
            extract_phone("Mobile: +91 98765 43210").as_deref(),
            Some("+91 98765 43210")
        );
        assert_eq!(
            extract_phone("Phone: 8 8 8 8 5 8 5 6 9 5").as_deref(),
            Some("8888585695")
        );
        assert_eq!(extract_phone("Tenure: 2015-2019"), None);
    }

    #[test]
    fn clean_headline_field_strips_stray_markdown_markers() {
        assert_eq!(
            clean_headline_field("Executive-Equity advisor.*"),
            "Executive-Equity advisor."
        );
        assert_eq!(
            clean_headline_field("_**Senior `Backend` Engineer**_"),
            "Senior Backend Engineer"
        );
    }

    #[test]
    fn split_title_at_company_handles_unicode_safely() {
        assert_eq!(
            split_title_at_company("İstanbul Lead at Acme Corp"),
            Some(("İstanbul Lead".to_string(), "Acme Corp".to_string()))
        );
    }
}
