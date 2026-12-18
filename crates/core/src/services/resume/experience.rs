use chrono::Datelike;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

use super::parse::{
    clean_headline_field, looks_like_company, looks_like_title, split_title_at_company,
    strip_trailing_date_range,
};
use super::ResumeSections;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExperienceEntry {
    pub title: Option<String>,
    pub company: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub is_current: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MonthInterval {
    start: i32,
    end: i32,
}

fn month_index(year: i32, month: i32) -> i32 {
    year * 12 + (month - 1)
}

fn parse_month_name(s: &str) -> Option<i32> {
    match s.to_lowercase().trim_end_matches('.') {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

fn current_year_month() -> (i32, i32) {
    let now = chrono::Utc::now();
    (now.year(), now.month() as i32)
}

fn date_range_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        const MONTH: &str = r"(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)";
        const YEAR: &str = r"(?:19|20)\d{2}";

        // Branch 1: Explicit separator (-, –, —, to) — allows Month-Year, MM/YYYY, or Year-only.
        let start_sep = format!(
            r"(?:\b(?:\d{{1,2}}(?:st|nd|rd|th)?\s+)?(?P<sm>{MONTH})\.?\s*[-,/]?\s*(?P<sy>{YEAR})\b|\b(?P<sy_rev>{YEAR})\s+(?P<sm_rev>{MONTH})\.?|\b(?P<smn>0?[1-9]|1[0-2])[/\-](?P<syn>{YEAR})\b|\b(?P<syo>{YEAR})\b)"
        );
        let end_sep = format!(
            r"(?:(?P<present>present|current|till\s+date|till\s+now|now|ongoing)|\b(?:\d{{1,2}}(?:st|nd|rd|th)?\s+)?(?P<em>{MONTH})\.?\s*[-,/]?\s*(?P<ey>{YEAR})\b|\b(?P<ey_rev>{YEAR})\s+(?P<em_rev>{MONTH})\.?|\b(?P<emn>0?[1-9]|1[0-2])[/\-](?P<eyn>{YEAR})\b|\b(?P<eyo>{YEAR})\b)"
        );
        let branch_sep = format!(r"{start_sep}\s*(?:-+|–+|—+|\bto\b)\s*{end_sep}");

        // Branch 2: Whitespace-only separation — requires explicit Month+Year on start (no bare years)
        // and explicit Month+Year or explicit present marker on end, avoiding false positives like "2017 2019".
        let start_ws = format!(
            r"(?:\b(?:\d{{1,2}}(?:st|nd|rd|th)?\s+)?(?P<sm_ws>{MONTH})\.?\s*[-,/]?\s*(?P<sy_ws>{YEAR})\b|\b(?P<sy_rev_ws>{YEAR})\s+(?P<sm_rev_ws>{MONTH})\.?|\b(?P<smn_ws>0?[1-9]|1[0-2])[/\-](?P<syn_ws>{YEAR})\b)"
        );
        let end_ws = format!(
            r"(?:(?P<present_ws>\b(?:present|current|till\s+date|till\s+now|ongoing)\b)|\b(?:\d{{1,2}}(?:st|nd|rd|th)?\s+)?(?P<em_ws>{MONTH})\.?\s*[-,/]?\s*(?P<ey_ws>{YEAR})\b|\b(?P<ey_rev_ws>{YEAR})\s+(?P<em_rev_ws>{MONTH})\.?|\b(?P<emn_ws>0?[1-9]|1[0-2])[/\-](?P<eyn_ws>{YEAR})\b)"
        );
        let branch_ws = format!(r"{start_ws}\s+{end_ws}");

        Regex::new(&format!(r"(?i)(?:{branch_sep}|{branch_ws})"))
            .expect("valid date_range regex")
    })
}

fn parse_date_range(line: &str) -> Option<(String, String, bool, MonthInterval, usize, usize)> {
    let caps = date_range_regex().captures(line)?;
    let full = caps.get(0)?;
    let (cur_y, cur_m) = current_year_month();
    let max_ym = month_index(cur_y, cur_m);

    let (sy, sm, start_str, start_year_only) = if let (Some(m), Some(y)) = (
        caps.name("sm").or_else(|| caps.name("sm_ws")),
        caps.name("sy").or_else(|| caps.name("sy_ws")),
    ) {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo = parse_month_name(m.as_str())?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false)
    } else if let (Some(m), Some(y)) = (
        caps.name("sm_rev").or_else(|| caps.name("sm_rev_ws")),
        caps.name("sy_rev").or_else(|| caps.name("sy_rev_ws")),
    ) {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo = parse_month_name(m.as_str())?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false)
    } else if let (Some(m), Some(y)) = (
        caps.name("smn").or_else(|| caps.name("smn_ws")),
        caps.name("syn").or_else(|| caps.name("syn_ws")),
    ) {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo: i32 = m.as_str().parse().ok()?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false)
    } else {
        let y = caps.name("syo")?;
        let yr: i32 = y.as_str().parse().ok()?;
        (yr, 1, format!("{yr:04}"), true)
    };

    if sy < 1970 {
        return None;
    }

    let (ey, em, end_str, is_current, end_year_only) =
        if caps.name("present").is_some() || caps.name("present_ws").is_some() {
            (cur_y, cur_m, "Present".to_string(), true, false)
        } else if let (Some(m), Some(y)) = (
            caps.name("em").or_else(|| caps.name("em_ws")),
            caps.name("ey").or_else(|| caps.name("ey_ws")),
        ) {
            let yr: i32 = y.as_str().parse().ok()?;
            let mo = parse_month_name(m.as_str())?;
            (yr, mo, format!("{yr:04}-{mo:02}"), false, false)
        } else if let (Some(m), Some(y)) = (
            caps.name("em_rev").or_else(|| caps.name("em_rev_ws")),
            caps.name("ey_rev").or_else(|| caps.name("ey_rev_ws")),
        ) {
            let yr: i32 = y.as_str().parse().ok()?;
            let mo = parse_month_name(m.as_str())?;
            (yr, mo, format!("{yr:04}-{mo:02}"), false, false)
        } else if let (Some(m), Some(y)) = (
            caps.name("emn").or_else(|| caps.name("emn_ws")),
            caps.name("eyn").or_else(|| caps.name("eyn_ws")),
        ) {
            let yr: i32 = y.as_str().parse().ok()?;
            let mo: i32 = m.as_str().parse().ok()?;
            (yr, mo, format!("{yr:04}-{mo:02}"), false, false)
        } else {
            let y = caps.name("eyo")?;
            let yr: i32 = y.as_str().parse().ok()?;
            (yr, 1, format!("{yr:04}"), false, true)
        };

    let start_ym = month_index(sy, sm);
    let mut end_ym = month_index(ey, em);

    if start_ym > end_ym || start_ym > max_ym + 12 {
        return None;
    }
    if end_ym > max_ym {
        end_ym = max_ym;
    }

    // For month-level ranges ("Jan 2020 - Dec 2020"), inclusive (+1) = 12 months.
    // For year-only ranges ("2019 - 2021"), end_ym - start_ym = 24 months (or 12 if same year).
    let interval_end = if start_year_only && end_year_only {
        if start_ym == end_ym {
            start_ym + 11
        } else {
            end_ym - 1
        }
    } else {
        end_ym
    };

    Some((
        start_str,
        end_str,
        is_current,
        MonthInterval {
            start: start_ym,
            end: interval_end,
        },
        full.start(),
        full.end(),
    ))
}

/// Merge overlapping or adjacent month intervals and return total years rounded to 1 decimal place.
fn merge_and_sum_years(mut intervals: Vec<MonthInterval>) -> Option<f32> {
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.end.cmp(&b.end)));

    let mut merged: Vec<MonthInterval> = Vec::with_capacity(intervals.len());
    for iv in intervals {
        if let Some(last) = merged.last_mut() {
            if iv.start <= last.end + 1 {
                last.end = last.end.max(iv.end);
                continue;
            }
        }
        merged.push(iv);
    }

    let total_months: i32 = merged.iter().map(|iv| (iv.end - iv.start + 1).max(0)).sum();
    if total_months <= 0 {
        return None;
    }
    let years = (total_months as f32 / 12.0 * 10.0).round() / 10.0;
    Some(years)
}

fn extract_explicit_years_fallback(
    raw_text: &str,
    file_name: &str,
    sections: &ResumeSections,
) -> Option<f32> {
    static EXP_YEARS_RE: OnceLock<Regex> = OnceLock::new();
    let exp_re = EXP_YEARS_RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(\d{1,2}(?:\.\d)?)\s*\+?\s*(?:years?|yrs?)\s*(?:(\d{1,2})\s*(?:months?|mos?))?\s*(?:of\s+)?(?:experience|exp\.?|in\s+)",
        )
        .expect("valid exp_years regex")
    });

    for line in sections.header.iter().chain(sections.summary.iter()) {
        if let Some(caps) = exp_re.captures(line) {
            if let Some(y) = caps.get(1).and_then(|m| m.as_str().parse::<f32>().ok()) {
                let m = caps
                    .get(2)
                    .and_then(|m| m.as_str().parse::<f32>().ok())
                    .unwrap_or(0.0);
                let total = ((y + m / 12.0) * 10.0).round() / 10.0;
                if total > 0.0 && total <= 50.0 {
                    return Some(total);
                }
            }
        }
    }

    if let Some(caps) = exp_re.captures(raw_text) {
        if let Some(y) = caps.get(1).and_then(|m| m.as_str().parse::<f32>().ok()) {
            let m = caps
                .get(2)
                .and_then(|m| m.as_str().parse::<f32>().ok())
                .unwrap_or(0.0);
            let total = ((y + m / 12.0) * 10.0).round() / 10.0;
            if total > 0.0 && total <= 50.0 {
                return Some(total);
            }
        }
    }

    // Naukri-style filename tag: e.g. "Naukri_BalaKumar[5y_0m].doc"
    static FN_EXP_RE: OnceLock<Regex> = OnceLock::new();
    let fn_re = FN_EXP_RE.get_or_init(|| {
        Regex::new(r"(?i)\[(\d{1,2})y[_\s]*(\d{1,2})m\]").expect("valid fn_exp regex")
    });
    if let Some(caps) = fn_re.captures(file_name) {
        if let (Some(y), Some(m)) = (
            caps.get(1).and_then(|m| m.as_str().parse::<f32>().ok()),
            caps.get(2).and_then(|m| m.as_str().parse::<f32>().ok()),
        ) {
            let total = ((y + m / 12.0) * 10.0).round() / 10.0;
            if total > 0.0 && total <= 50.0 {
                return Some(total);
            }
        }
    }

    None
}

/// Extract structured work history entries and overlap-merged total years of experience.
pub fn extract_experience_timeline(
    raw_text: &str,
    file_name: &str,
    sections: &ResumeSections,
) -> (Vec<ExperienceEntry>, Option<f32>) {
    let mut entries = Vec::new();
    let mut intervals = Vec::new();

    let lines = &sections.experience;
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.len() > 140 {
            continue;
        }

        if let Some((start_date, end_date, is_current, interval, dr_start, dr_end)) =
            parse_date_range(trimmed)
        {
            intervals.push(interval);

            // Remainder of line after removing the date range
            let mut rest = format!("{}{}", &trimmed[..dr_start], &trimmed[dr_end..]);
            rest = strip_trailing_date_range(&rest)
                .trim_matches(|c: char| matches!(c, '(' | ')' | '|' | '-' | '–' | '—' | ','))
                .trim()
                .to_string();

            let (mut title, mut company) = parse_title_company_from_fragment(&rest);

            // Check adjacent line(s) if title or company is still missing
            if title.is_none() || company.is_none() {
                for adj_idx in [idx.checked_sub(1), Some(idx + 1)].into_iter().flatten() {
                    if let Some(adj) = lines.get(adj_idx) {
                        let adj_trim = adj.trim();
                        let max_adj_len = if adj_trim.contains('|') { 200 } else { 140 };
                        if adj_trim.len() > max_adj_len || parse_date_range(adj_trim).is_some() {
                            continue;
                        }
                        let (adj_t, adj_c) = parse_title_company_from_fragment(adj_trim);
                        if title.is_none() {
                            title = adj_t;
                        }
                        if company.is_none() {
                            company = adj_c;
                        }
                        if title.is_some() && company.is_some() {
                            break;
                        }
                    }
                }
            }

            let title = title
                .map(|t| clean_headline_field(&t))
                .filter(|t| !t.is_empty());
            let company = company
                .map(|c| clean_headline_field(&c))
                .filter(|c| !c.is_empty());

            if title.is_some() || company.is_some() {
                entries.push(ExperienceEntry {
                    title,
                    company,
                    start_date: Some(start_date),
                    end_date: Some(end_date),
                    is_current,
                });
            }
        }
    }

    let total_years = merge_and_sum_years(intervals)
        .or_else(|| extract_explicit_years_fallback(raw_text, file_name, sections));

    (entries, total_years)
}

const DESCRIPTION_STOP_WORDS: &[&str] = &[
    "responsible",
    "managing",
    "manage",
    "handling",
    "handle",
    "working",
    "worked",
    "leading",
    "building",
    "developing",
    "developed",
    "designing",
    "designed",
    "executing",
    "executed",
    "advising",
    "assisting",
    "assisted",
    "providing",
    "provided",
    "analyzing",
    "analysing",
    "maintaining",
    "supporting",
    "overseeing",
    "coordinating",
    "creating",
    "delivering",
    "driving",
    "performing",
    "looking",
    "seeking",
    "specializing",
    "versed",
    "involved",
    "engaged",
    "dealing",
    "trading",
    "selling",
    "buying",
    "ensuring",
    "achieving",
    "identifying",
    "assessing",
    "reporting",
    "with",
    "where",
    "which",
    "who",
    "currently",
    "previously",
    "duties",
    "responsibilities",
    "experience",
    "experienced",
    "for",
    "from",
    "since",
    "during",
    "using",
    "across",
    "including",
];

fn normalize_word_token(raw: &str) -> String {
    raw.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '(' | ')' | '[' | ']'))
        .to_lowercase()
}

fn word_spans(s: &str) -> Vec<(usize, usize, &str)> {
    let mut spans = Vec::new();
    let mut in_word = false;
    let mut start = 0;
    for (idx, ch) in s.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                spans.push((start, idx, &s[start..idx]));
                in_word = false;
            }
        } else if !in_word {
            start = idx;
            in_word = true;
        }
    }
    if in_word {
        spans.push((start, s.len(), &s[start..]));
    }
    spans
}

fn is_connector_token(tok: &str) -> bool {
    matches!(tok, "and" | "&" | "/" | "-" | "–" | "—")
}

fn has_strong_company_token(s: &str) -> bool {
    // Avoid classifying phrases like "Financial Analyst" as a company solely on "financial".
    s.split(|c: char| !c.is_alphanumeric())
        .any(|w| !w.is_empty() && !w.eq_ignore_ascii_case("financial") && looks_like_company(w))
}

fn extract_company_prefix(s: &str) -> Option<(String, &str)> {
    let spans = word_spans(s);
    let limit = spans.len().min(8);
    let mut last_valid: Option<(usize, usize)> = None;

    for i in 0..limit {
        let raw_tok = spans[i].2;
        if matches!(raw_tok, "-" | "–" | "—" | "•" | "|")
            || (raw_tok.starts_with('(') && last_valid.is_some())
        {
            break;
        }

        let norm = normalize_word_token(raw_tok);
        if norm.is_empty() {
            if last_valid.is_some() {
                break;
            }
            continue;
        }
        if DESCRIPTION_STOP_WORDS.contains(&norm.as_str())
            || (i == 0 && matches!(norm.as_str(), "a" | "an" | "the" | "provide"))
        {
            break;
        }

        let cand = s[..spans[i].1].trim_end_matches([',', ';', ':', '-', '–', '—']);
        let is_dangling_conn = matches!(norm.as_str(), "of" | "and" | "&");
        if !is_dangling_conn
            && looks_like_company(cand)
            && (!looks_like_title(cand) || has_strong_company_token(cand))
        {
            last_valid = Some((cand.len(), spans[i].1));

            if matches!(norm.as_str(), "ltd" | "limited" | "inc" | "corp" | "llp")
                || raw_tok.ends_with([',', ';', ':'])
            {
                break;
            }

            let next_is_company_cont = spans.get(i + 1).is_some_and(|(_, _, next_raw)| {
                let next_norm = normalize_word_token(next_raw);
                if DESCRIPTION_STOP_WORDS.contains(&next_norm.as_str()) {
                    return false;
                }
                looks_like_company(&next_norm)
                    || matches!(next_norm.as_str(), "of" | "and" | "&" | "india")
                    || (i + 2..limit.min(i + 4)).any(|j| {
                        let j_norm = normalize_word_token(spans[j].2);
                        !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str())
                            && looks_like_company(&j_norm)
                    })
            });
            if !next_is_company_cont {
                break;
            }
        } else if last_valid.is_some() && !is_dangling_conn {
            let has_upcoming_company = (i + 1..limit.min(i + 3)).any(|j| {
                let j_norm = normalize_word_token(spans[j].2);
                !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str()) && looks_like_company(&j_norm)
            });
            if !has_upcoming_company {
                break;
            }
        }
    }

    last_valid.map(|(end_clean, end_span)| (s[..end_clean].to_string(), s[end_span..].trim()))
}

fn extract_title_prefix(s: &str) -> Option<(String, &str)> {
    let spans = word_spans(s);
    let limit = spans.len().min(7);
    let mut last_valid: Option<(usize, usize)> = None;
    let mut of_remaining: usize = 0;

    for i in 0..limit {
        let raw_tok = spans[i].2;
        if matches!(raw_tok, "•" | "|") || (raw_tok.starts_with('(') && last_valid.is_some()) {
            break;
        }
        if matches!(raw_tok, "-" | "–" | "—") {
            let has_next_title = (i + 1..limit.min(i + 3)).any(|j| {
                let j_norm = normalize_word_token(spans[j].2);
                !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str()) && looks_like_title(&j_norm)
            });
            if last_valid.is_some() && !has_next_title {
                break;
            }
            continue;
        }

        let norm = normalize_word_token(raw_tok);
        if norm.is_empty() {
            if last_valid.is_some() {
                break;
            }
            continue;
        }
        if DESCRIPTION_STOP_WORDS.contains(&norm.as_str()) {
            break;
        }

        let cand = s[..spans[i].1].trim_end_matches([',', ';', ':', '-', '–', '—']);
        if of_remaining > 0 {
            if !is_connector_token(&norm) && norm != "of" && looks_like_title(cand) {
                last_valid = Some((cand.len(), spans[i].1));
            }
            of_remaining -= 1;
            if of_remaining == 0 || raw_tok.ends_with([',', ';', ':']) {
                break;
            }
            continue;
        }

        let is_dangling_conn = is_connector_token(&norm) || norm == "of";
        if !is_dangling_conn && looks_like_title(cand) {
            last_valid = Some((cand.len(), spans[i].1));

            if raw_tok.ends_with([',', ';', ':']) {
                break;
            }

            let Some((_, _, next_raw)) = spans.get(i + 1) else {
                break;
            };
            let next_norm = normalize_word_token(next_raw);
            if DESCRIPTION_STOP_WORDS.contains(&next_norm.as_str()) {
                break;
            }

            if next_norm == "of"
                && matches!(
                    norm.as_str(),
                    "head"
                        | "director"
                        | "lead"
                        | "manager"
                        | "specialist"
                        | "coordinator"
                        | "architect"
                )
                && spans
                    .get(i + 2)
                    .is_some_and(|(_, _, w)| !DESCRIPTION_STOP_WORDS.contains(&normalize_word_token(w).as_str()))
            {
                of_remaining = 2; // "of" + department noun
                continue;
            }

            let conn_to_title = is_connector_token(&next_norm)
                && (i + 2..limit.min(i + 5)).any(|j| {
                    let j_norm = normalize_word_token(spans[j].2);
                    !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str()) && looks_like_title(&j_norm)
                });
            let prefix_mod_to_title = matches!(
                norm.as_str(),
                "lead" | "associate" | "head" | "director" | "executive" | "intern"
            ) && (i + 1..limit.min(i + 3)).any(|j| {
                let j_norm = normalize_word_token(spans[j].2);
                !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str()) && looks_like_title(&j_norm)
            });
            let adjacent_title = looks_like_title(&next_norm);

            if !(conn_to_title || prefix_mod_to_title || adjacent_title) {
                break;
            }
        }
    }

    last_valid.map(|(end_clean, end_span)| (s[..end_clean].to_string(), s[end_span..].trim()))
}

fn find_ascii_ci_str(haystack: &str, needle_lower: &str) -> Option<usize> {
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

fn parse_title_company_from_fragment(fragment: &str) -> (Option<String>, Option<String>) {
    let clean = fragment.trim();
    if clean.is_empty() || clean.len() > 240 {
        return (None, None);
    }

    if let Some((left, right)) = split_title_at_company(clean) {
        return (Some(left), Some(right));
    }

    // Handle "Title at Company <long trailing description>" where right > 60 chars caused split_title_at_company to bail
    for sep in [" at ", " @ "] {
        if let Some(idx) = find_ascii_ci_str(clean, sep) {
            let left = clean[..idx].trim();
            let right = clean[idx + sep.len()..].trim();
            if !left.is_empty() && left.len() <= 60 {
                if let Some((comp, _)) = extract_company_prefix(right) {
                    return (Some(left.to_string()), Some(comp));
                }
            }
        }
    }

    if clean.contains('|') {
        let mut title = None;
        let mut company = None;
        for part in clean.split('|').map(str::trim).filter(|p| !p.is_empty()) {
            if company.is_none() {
                if looks_like_company(part) && (!looks_like_title(part) || has_strong_company_token(part)) {
                    company = Some(part.to_string());
                    continue;
                }
                if let Some((c, _)) = extract_company_prefix(part) {
                    company = Some(c);
                    continue;
                }
            }
            if title.is_none() {
                if looks_like_title(part) {
                    title = Some(part.to_string());
                    continue;
                }
                if let Some((t, _)) = extract_title_prefix(part) {
                    title = Some(t);
                    continue;
                }
            }
        }
        if title.is_some() || company.is_some() {
            return (title, company);
        }
    }

    if looks_like_company(clean) && (!looks_like_title(clean) || has_strong_company_token(clean)) {
        return (None, Some(clean.to_string()));
    }
    if looks_like_title(clean) {
        return (Some(clean.to_string()), None);
    }

    if let Some((comp, rest)) = extract_company_prefix(clean) {
        let rest_clean = rest
            .trim_start_matches(|c: char| matches!(c, '-' | '–' | '—' | '(' | ',' | ';' | ':' | '|'))
            .trim_end_matches(')')
            .trim();
        let title = if looks_like_title(rest_clean) {
            Some(rest_clean.to_string())
        } else {
            extract_title_prefix(rest_clean).map(|(t, _)| t)
        };
        return (title, Some(comp));
    }

    if let Some((title, rest)) = extract_title_prefix(clean) {
        let had_punct_sep = rest.starts_with(['-', '–', '—', '(', ',', ';', ':', '|']);
        let rest_clean = rest
            .trim_start_matches(|c: char| matches!(c, '-' | '–' | '—' | '(' | ',' | ';' | ':' | '|'))
            .trim_end_matches(')')
            .trim();
        let company = if !rest_clean.is_empty()
            && (had_punct_sep
                || !rest_clean
                    .split_whitespace()
                    .next()
                    .is_some_and(|w| DESCRIPTION_STOP_WORDS.contains(&normalize_word_token(w).as_str())))
        {
            if looks_like_company(rest_clean)
                && (!looks_like_title(rest_clean) || has_strong_company_token(rest_clean))
            {
                Some(rest_clean.to_string())
            } else {
                extract_company_prefix(rest_clean).map(|(c, _)| c)
            }
        } else {
            None
        };
        return (Some(title), company);
    }

    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::resume::segment_resume;

    #[test]
    fn merges_overlapping_intervals_and_extracts_entries() {
        let text = "\
Experience
Senior Engineer at Acme Corp (Jan 2020 - Dec 2022)
Consultant at Beta Solutions (Jun 2021 - Dec 2021)
Backend Developer at Gamma Tech (Jan 2018 - Dec 2019)
";
        let sections = segment_resume(text);
        let (entries, years) = extract_experience_timeline(text, "cv.pdf", &sections);

        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].title.as_deref(), Some("Senior Engineer"));
        assert_eq!(entries[0].company.as_deref(), Some("Acme Corp"));
        // 2018-01..2019-12 (24m) + 2020-01..2022-12 (36m) = 60m = 5.0 years
        // (2021-06..2021-12 overlaps 2020..2022 and is not double-counted)
        assert_eq!(years, Some(5.0));
    }

    #[test]
    fn falls_back_to_explicit_years_and_naukri_filename() {
        let text = "Summary\nSoftware Engineer with 4+ years of experience in Rust.";
        let sections = segment_resume(text);
        let (_entries, years) = extract_experience_timeline(text, "cv.pdf", &sections);
        assert_eq!(years, Some(4.0));

        let plain = "Just a resume with no dates";
        let sec2 = segment_resume(plain);
        let (_e2, y2) = extract_experience_timeline(plain, "Naukri_BalaKumar[5y_0m].doc", &sec2);
        assert_eq!(y2, Some(5.0));
    }

    #[test]
    fn parses_whitespace_separated_month_year_dates_without_loosening_bare_years() {
        let dr1 = parse_date_range("Feb 2020 Jan 2022").expect("Feb 2020 Jan 2022 should parse");
        assert_eq!(dr1.0, "2020-02");
        assert_eq!(dr1.1, "2022-01");
        assert!(!dr1.2);

        let dr2 = parse_date_range("OCT -2020 AUG -2021").expect("OCT -2020 AUG -2021 should parse");
        assert_eq!(dr2.0, "2020-10");
        assert_eq!(dr2.1, "2021-08");
        assert!(!dr2.2);

        let dr3 = parse_date_range("NOVEMBER 2021 CURRENT").expect("NOVEMBER 2021 CURRENT should parse");
        assert_eq!(dr3.0, "2021-11");
        assert_eq!(dr3.1, "Present");
        assert!(dr3.2);

        // Year-only pairs without an explicit separator must still be rejected
        assert_eq!(parse_date_range("2017 2019"), None);
        assert_eq!(parse_date_range("Graduated Jan 2020 2022 batch"), None);
        assert_eq!(parse_date_range("Since Jan 2020 presentation was ready"), None);
    }

    #[test]
    fn keeps_long_pipe_delimited_adjacent_lines() {
        let adj_line = "Senior Equity Dealer and Research Analyst | First Choice Financial Services Ltd | Chennai, Tamilnadu";
        assert!(adj_line.len() > 90 && adj_line.len() <= 140);

        let text = format!(
            "Work History\nOCTOBER 2020 - OCTOBER 2021\n{adj_line}\n"
        );
        let sections = segment_resume(&text);
        let (entries, years) = extract_experience_timeline(&text, "Naukri_VigneshKumarM[1y_6m].pdf", &sections);

        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].title.as_deref(),
            Some("Senior Equity Dealer and Research Analyst")
        );
        assert_eq!(
            entries[0].company.as_deref(),
            Some("First Choice Financial Services Ltd")
        );
        assert_eq!(entries[0].start_date.as_deref(), Some("2020-10"));
        assert_eq!(entries[0].end_date.as_deref(), Some("2021-10"));
        assert_eq!(years, Some(1.1));
    }

    #[test]
    fn extracts_title_and_company_prefixes_from_inline_descriptions() {
        // Inline role description exceeding 100 chars after stripping the date range
        let line = "June 2022 - Present Equity advisor Equity and Derivative dealer managing client equity portfolios and executing trades";
        let text = format!("Experience\n{line}\n");
        let sections = segment_resume(&text);
        let (entries, _) = extract_experience_timeline(&text, "cv.pdf", &sections);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title.as_deref(), Some("Equity advisor"));
        assert_eq!(entries[0].start_date.as_deref(), Some("2022-06"));
        assert_eq!(entries[0].end_date.as_deref(), Some("Present"));
        assert!(entries[0].is_current);

        // Long (>100 char) fragment with multi-word modifier title + description
        let (t1, c1) = parse_title_company_from_fragment(
            "Lead Backend Engineer building distributed financial systems and high throughput microservices in Rust and PostgreSQL",
        );
        assert_eq!(t1.as_deref(), Some("Lead Backend Engineer"));
        assert_eq!(c1, None);

        // Long (>100 char) fragment with company + inline title/description
        let (t2, c2) = parse_title_company_from_fragment(
            "Motilal Oswal Financial Services Pvt Ltd - Equity Advisor managing HNI equity and derivative client portfolios across NSE",
        );
        assert_eq!(t2.as_deref(), Some("Equity Advisor"));
        assert_eq!(c2.as_deref(), Some("Motilal Oswal Financial Services Pvt Ltd"));

        // Long (>100 char) "Title at Company <description>"
        let (t3, c3) = parse_title_company_from_fragment(
            "Relationship Manager at HDFC Securities Ltd handling wealth management, mutual funds, and equity advisory for retail clients",
        );
        assert_eq!(t3.as_deref(), Some("Relationship Manager"));
        assert_eq!(c3.as_deref(), Some("HDFC Securities Ltd"));
    }
}
