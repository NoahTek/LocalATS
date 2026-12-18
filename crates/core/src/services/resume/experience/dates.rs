use chrono::Datelike;
use regex::Regex;
use std::sync::OnceLock;

use super::super::ResumeSections;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MonthInterval {
    pub(super) start: i32,
    pub(super) end: i32,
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

pub(super) fn parse_date_range(
    line: &str,
) -> Option<(String, String, bool, MonthInterval, usize, usize)> {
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
pub(super) fn merge_and_sum_years(mut intervals: Vec<MonthInterval>) -> Option<f32> {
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

pub(super) fn extract_explicit_years_fallback(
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
