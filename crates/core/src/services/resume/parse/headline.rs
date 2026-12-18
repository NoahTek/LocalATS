use crate::services::resume::{LocationDatabase, ResumeSections};

use super::name::to_title_case;
use super::{find_ascii_ci, strip_prefix_ascii_ci};

fn is_blank_placeholder(val: &str) -> bool {
    let lower = val.trim().to_lowercase();
    lower.is_empty()
        || matches!(lower.as_str(), "-" | "n/a" | "na" | "none" | "nil" | "not mentioned")
}

pub(super) fn extract_experience_headline(
    text: &str,
    sections: &ResumeSections,
) -> (Option<String>, Option<String>) {
    let (mut found_title, mut found_company) = extract_experience_headline_raw(text, sections);
    if let Some(ref mut c) = found_company {
        if let Some(idx) = find_ascii_ci(c, " as an ") {
            let role = c[idx + 7..].trim().to_string();
            *c = c[..idx].trim().to_string();
            if found_title.as_deref() == Some("Working") || found_title.is_none() {
                found_title = Some(role);
            }
        } else if let Some(idx) = find_ascii_ci(c, " as a ") {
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
    let loc_db = LocationDatabase::global();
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
    sections: &ResumeSections,
) -> (Option<String>, Option<String>) {
    let mut found_title = None;
    let mut found_company = None;

    // Tier 1: Explicit key-value labels in the top 40 lines
    for line in text.lines().take(40) {
        let trimmed = line.trim();

        if found_title.is_none() {
            for prefix in [
                "current designation:",
                "designation:",
                "current title:",
                "job title:",
                "role:",
                "position:",
            ] {
                if let Some(rest) = strip_prefix_ascii_ci(trimmed, prefix) {
                    let val = rest.trim();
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
                if let Some(rest) = strip_prefix_ascii_ci(trimmed, prefix) {
                    let val = rest.trim();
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
            for pat in [
                "currently working with ",
                "currently working at ",
                "working with ",
                "working at ",
                "worked with ",
                "worked at ",
            ] {
                if let Some(idx) = find_ascii_ci(trimmed, pat) {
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
        } else if found_title.is_none() && looks_like_title(&clean) && !looks_like_company(&clean)
        {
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
        if let Some(idx) = find_ascii_ci(c, " as an ") {
            let role = c[idx + 7..].trim().to_string();
            *c = c[..idx].trim().to_string();
            if found_title.as_deref() == Some("Working") || found_title.is_none() {
                found_title = Some(role);
            }
        } else if let Some(idx) = find_ascii_ci(c, " as a ") {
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

pub(in crate::services::resume) fn clean_headline_field(s: &str) -> String {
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
            if let Some(rest) = strip_prefix_ascii_ci(&out, prefix) {
                out = rest.trim().to_string();
                break;
            }
        }
    }

    // Strip ": As <Role>" suffix (e.g. "HDFC Securities Ltd. : As Relationship Manager")
    if let Some(idx) = find_ascii_ci(&out, " : as ") {
        out = out[..idx].trim().to_string();
    }
    // Strip " as <Role>" suffix on company names (e.g. "VKALP Bpo Services as process associate in")
    if let Some(idx) = find_ascii_ci(&out, " as ") {
        out = out[..idx].trim().to_string();
    }
    // Strip "(currently working ...)" suffix
    if let Some(idx) = find_ascii_ci(&out, "(currently working") {
        out = out[..idx].trim().to_string();
    }

    // Strip unparenthesized trailing date ranges like "May 2018 - Till Date"
    let months = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
        "january", "february", "march", "april", "june", "july", "august", "september",
        "october", "november", "december",
    ];
    for m in months {
        let needle = format!(" {m} ");
        if let Some(idx) = find_ascii_ci(&out, &needle) {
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

pub(in crate::services::resume) fn strip_trailing_date_range(s: &str) -> String {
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

pub(in crate::services::resume) fn split_title_at_company(s: &str) -> Option<(String, String)> {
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

pub(in crate::services::resume) fn looks_like_company(s: &str) -> bool {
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

pub(in crate::services::resume) fn looks_like_title(s: &str) -> bool {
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
