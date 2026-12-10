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
        Regex::new(
            r"(?i)(?:(?:\d{1,2}(?:st|nd|rd|th)?\s+)?(?P<sm>jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?\s*[-,/]?\s*(?P<sy>(?:19|20)\d{2})|(?P<sy_rev>(?:19|20)\d{2})\s+(?P<sm_rev>jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?|(?P<smn>0?[1-9]|1[0-2])[/\-](?P<syn>(?:19|20)\d{2})|(?P<syo>(?:19|20)\d{2}))\s*(?:-|–|—|\bto\b)\s*(?:(?P<present>present|current|till\s+date|till\s+now|now|ongoing)|(?:\d{1,2}(?:st|nd|rd|th)?\s+)?(?P<em>jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?\s*[-,/]?\s*(?P<ey>(?:19|20)\d{2})|(?P<ey_rev>(?:19|20)\d{2})\s+(?P<em_rev>jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?|(?P<emn>0?[1-9]|1[0-2])[/\-](?P<eyn>(?:19|20)\d{2})|(?P<eyo>(?:19|20)\d{2}))",
        )
        .expect("valid date_range regex")
    })
}

fn parse_date_range(line: &str) -> Option<(String, String, bool, MonthInterval, usize, usize)> {
    let caps = date_range_regex().captures(line)?;
    let full = caps.get(0)?;
    let (cur_y, cur_m) = current_year_month();
    let max_ym = month_index(cur_y, cur_m);

    let (sy, sm, start_str, start_year_only) = if let (Some(m), Some(y)) =
        (caps.name("sm"), caps.name("sy"))
    {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo = parse_month_name(m.as_str())?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false)
    } else if let (Some(m), Some(y)) = (caps.name("sm_rev"), caps.name("sy_rev")) {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo = parse_month_name(m.as_str())?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false)
    } else if let (Some(m), Some(y)) = (caps.name("smn"), caps.name("syn")) {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo: i32 = m.as_str().parse().ok()?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false)
    } else if let Some(y) = caps.name("syo") {
        let yr: i32 = y.as_str().parse().ok()?;
        (yr, 1, format!("{yr:04}"), true)
    } else {
        return None;
    };

    if sy < 1970 {
        return None;
    }

    let (ey, em, end_str, is_current, end_year_only) = if caps.name("present").is_some() {
        (cur_y, cur_m, "Present".to_string(), true, false)
    } else if let (Some(m), Some(y)) = (caps.name("em"), caps.name("ey")) {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo = parse_month_name(m.as_str())?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false, false)
    } else if let (Some(m), Some(y)) = (caps.name("em_rev"), caps.name("ey_rev")) {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo = parse_month_name(m.as_str())?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false, false)
    } else if let (Some(m), Some(y)) = (caps.name("emn"), caps.name("eyn")) {
        let yr: i32 = y.as_str().parse().ok()?;
        let mo: i32 = m.as_str().parse().ok()?;
        (yr, mo, format!("{yr:04}-{mo:02}"), false, false)
    } else if let Some(y) = caps.name("eyo") {
        let yr: i32 = y.as_str().parse().ok()?;
        (yr, 1, format!("{yr:04}"), false, true)
    } else {
        return None;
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
                        if adj_trim.len() > 90 || parse_date_range(adj_trim).is_some() {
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

fn parse_title_company_from_fragment(fragment: &str) -> (Option<String>, Option<String>) {
    let clean = fragment.trim();
    if clean.is_empty() || clean.len() > 100 {
        return (None, None);
    }

    if let Some((left, right)) = split_title_at_company(clean) {
        return (Some(left), Some(right));
    }

    if clean.contains('|') {
        let mut title = None;
        let mut company = None;
        for part in clean.split('|').map(str::trim).filter(|p| !p.is_empty()) {
            if company.is_none() && looks_like_company(part) {
                company = Some(part.to_string());
            } else if title.is_none() && looks_like_title(part) {
                title = Some(part.to_string());
            }
        }
        if title.is_some() || company.is_some() {
            return (title, company);
        }
    }

    if looks_like_company(clean) {
        (None, Some(clean.to_string()))
    } else if looks_like_title(clean) {
        (Some(clean.to_string()), None)
    } else {
        (None, None)
    }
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
}
