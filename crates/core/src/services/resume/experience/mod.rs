use serde::{Deserialize, Serialize};

use super::parse::{clean_headline_field, strip_trailing_date_range};
use super::ResumeSections;

mod dates;
mod fragment;

use dates::{extract_explicit_years_fallback, merge_and_sum_years, parse_date_range};
use fragment::parse_title_company_from_fragment;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExperienceEntry {
    pub title: Option<String>,
    pub company: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub is_current: bool,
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

        let dr2 =
            parse_date_range("OCT -2020 AUG -2021").expect("OCT -2020 AUG -2021 should parse");
        assert_eq!(dr2.0, "2020-10");
        assert_eq!(dr2.1, "2021-08");
        assert!(!dr2.2);

        let dr3 =
            parse_date_range("NOVEMBER 2021 CURRENT").expect("NOVEMBER 2021 CURRENT should parse");
        assert_eq!(dr3.0, "2021-11");
        assert_eq!(dr3.1, "Present");
        assert!(dr3.2);

        // Year-only pairs without an explicit separator must still be rejected
        assert_eq!(parse_date_range("2017 2019"), None);
        assert_eq!(parse_date_range("Graduated Jan 2020 2022 batch"), None);
        assert_eq!(
            parse_date_range("Since Jan 2020 presentation was ready"),
            None
        );
    }

    #[test]
    fn keeps_long_pipe_delimited_adjacent_lines() {
        let adj_line = "Senior Equity Dealer and Research Analyst | First Choice Financial Services Ltd | Chennai, Tamilnadu";
        assert!(adj_line.len() > 90 && adj_line.len() <= 140);

        let text = format!("Work History\nOCTOBER 2020 - OCTOBER 2021\n{adj_line}\n");
        let sections = segment_resume(&text);
        let (entries, years) =
            extract_experience_timeline(&text, "Naukri_VigneshKumarM[1y_6m].pdf", &sections);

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
        assert_eq!(
            c2.as_deref(),
            Some("Motilal Oswal Financial Services Pvt Ltd")
        );

        // Long (>100 char) "Title at Company <description>"
        let (t3, c3) = parse_title_company_from_fragment(
            "Relationship Manager at HDFC Securities Ltd handling wealth management, mutual funds, and equity advisory for retail clients",
        );
        assert_eq!(t3.as_deref(), Some("Relationship Manager"));
        assert_eq!(c3.as_deref(), Some("HDFC Securities Ltd"));
    }
}
