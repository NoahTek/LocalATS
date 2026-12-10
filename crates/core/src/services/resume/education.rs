use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

use super::ResumeSections;

const EDU_JSON: &str = include_str!("../education_rules.json");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EducationEntry {
    pub level: String,
    pub specialization: Option<String>,
    pub institution: Option<String>,
    pub graduation_year: Option<u16>,
    pub rank: u8,
    pub canonical: String,
}

impl EducationEntry {
    pub fn format_canonical(level: &str, specialization: Option<&str>) -> String {
        match specialization {
            Some(spec) if !spec.is_empty() && !spec.eq_ignore_ascii_case("General") => {
                format!("{level} in {spec}")
            }
            _ => level.to_string(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct EduData {
    degrees: Vec<DegreeRuleRaw>,
    specializations: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct DegreeRuleRaw {
    pattern: String,
    level: String,
    rank: u8,
}

struct CompiledDegreeRule {
    regex: Regex,
    level: String,
    rank: u8,
}

struct CompiledSpec {
    regex: Regex,
    canonical: String,
}

pub struct EducationDatabase {
    degree_rules: Vec<CompiledDegreeRule>,
    specs: Vec<CompiledSpec>,
    pronoun_me_re: Regex,
    year_re: Regex,
    institution_re: Regex,
}

impl EducationDatabase {
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<EducationDatabase> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            Self::from_json(EDU_JSON).expect("bundled education_rules.json must be valid")
        })
    }

    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        let data: EduData = serde_json::from_str(raw)?;
        let degree_rules = data
            .degrees
            .into_iter()
            .filter_map(|r| {
                Regex::new(&r.pattern)
                    .ok()
                    .map(|regex| CompiledDegreeRule {
                        regex,
                        level: r.level,
                        rank: r.rank,
                    })
            })
            .collect();

        // Sort specialization keys longest-first for deterministic matching.
        let mut spec_pairs: Vec<(String, String)> = data.specializations.into_iter().collect();
        spec_pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

        let specs = spec_pairs
            .into_iter()
            .filter_map(|(key, canonical)| {
                let pat = format!(r"(?i)\b{}\b", regex::escape(&key));
                Regex::new(&pat)
                    .ok()
                    .map(|regex| CompiledSpec { regex, canonical })
            })
            .collect();

        let pronoun_me_re =
            Regex::new(r"(?i)\b(?:help|give|allow|provide|for|with|in|by|about|to)\s+me\b")
                .expect("valid pronoun_me regex");
        let year_re = Regex::new(r"\b(19[7-9]\d|20[0-3]\d)\b").expect("valid year regex");
        let institution_re = Regex::new(
            r"(?i)\b(?:university|institute|college|school|iit|nit|iiit|bits|academy|polytechnic)\b",
        )
        .expect("valid institution regex");

        Ok(Self {
            degree_rules,
            specs,
            pronoun_me_re,
            year_re,
            institution_re,
        })
    }

    /// Extract all deduplicated education entries sorted by rank descending.
    pub fn extract_educations(
        &self,
        raw_text: &str,
        sections: &ResumeSections,
    ) -> Vec<EducationEntry> {
        let mut entries = Vec::new();

        // 1. Primary pass on dedicated Education section
        if !sections.education.is_empty() {
            self.scan_lines(&sections.education, false, &mut entries);
        }

        // 2. Also scan header for headline degrees (e.g., "Jane Doe, MBA")
        if !sections.header.is_empty() {
            self.scan_lines(&sections.header, true, &mut entries);
        }

        // 3. Fallback to full raw_text if no Education section was detected
        if sections.education.is_empty() {
            let all_lines: Vec<String> = raw_text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            self.scan_lines(&all_lines, true, &mut entries);
        }

        dedup_and_sort_educations(entries)
    }

    fn scan_lines(
        &self,
        lines: &[String],
        strict_verb_guard: bool,
        out: &mut Vec<EducationEntry>,
    ) {
        for (i, line) in lines.iter().enumerate() {
            let lower = line.to_lowercase();
            if lower.contains("to be an asset")
                || lower.contains("give me")
                || lower.contains("provide me")
            {
                continue;
            }
            if strict_verb_guard && self.is_lone_verb(&lower) {
                continue;
            }

            for rule in &self.degree_rules {
                let Some(m) = rule.regex.find(line) else {
                    continue;
                };
                if self.is_lone_verb(&lower) {
                    continue;
                }

                let start_idx = m.start();
                let end_idx = m.end();
                let tail = &line[end_idx..];

                let delim_idx = [",", ";", "|"]
                    .iter()
                    .filter_map(|d| tail.find(d))
                    .min();

                let context_window = if let Some(d) = delim_idx {
                    line[start_idx..end_idx + d].to_string()
                } else {
                    let max_end = line
                        .char_indices()
                        .map(|(idx, _)| idx)
                        .find(|&idx| idx >= end_idx + 80)
                        .unwrap_or(line.len());
                    let mut win = line[start_idx..max_end].to_string();
                    if !line.contains('(') {
                        if let Some(next_line) = lines.get(i + 1) {
                            win.push(' ');
                            win.push_str(next_line.trim());
                        }
                    }
                    win
                };

                let specialization = self.find_specialization(&context_window);

                let graduation_year = self
                    .extract_graduation_year(line)
                    .or_else(|| lines.get(i + 1).and_then(|n| self.extract_graduation_year(n)));
                let institution = self.extract_institution(line, lines.get(i + 1).map(String::as_str));
                let canonical =
                    EducationEntry::format_canonical(&rule.level, specialization.as_deref());

                out.push(EducationEntry {
                    level: rule.level.clone(),
                    specialization,
                    institution,
                    graduation_year,
                    rank: rule.rank,
                    canonical,
                });
            }
        }
    }

    fn is_lone_verb(&self, lower: &str) -> bool {
        let clean = lower.trim();
        if clean == "be"
            || clean == "me"
            || clean.starts_with("to be ")
            || clean.contains("will be")
            || clean.contains("can be")
            || self.pronoun_me_re.is_match(clean)
        {
            if !clean.contains("b.e")
                && !clean.contains("m.e")
                && !clean.contains("bachelor")
                && !clean.contains("master")
            {
                return true;
            }
        }
        false
    }

    fn find_specialization(&self, text: &str) -> Option<String> {
        let mut lower_clean = text.to_lowercase();
        for prefix in [
            "bachelor of commerce",
            "master of commerce",
            "b.com",
            "m.com",
        ] {
            lower_clean = lower_clean.replace(prefix, "");
        }

        for spec in &self.specs {
            if spec.regex.is_match(&lower_clean) {
                return Some(spec.canonical.clone());
            }
        }
        None
    }

    fn extract_graduation_year(&self, text: &str) -> Option<u16> {
        // Prefer the last plausible year in the window (e.g., "2017 - 2021" -> 2021)
        self.year_re
            .find_iter(text)
            .filter_map(|m| m.as_str().parse::<u16>().ok())
            .last()
    }

    fn extract_institution(&self, line: &str, next_line: Option<&str>) -> Option<String> {
        for candidate_line in std::iter::once(line).chain(next_line) {
            for segment in candidate_line.split(|c| matches!(c, ',' | '|' | ';')) {
                let seg = segment.trim();
                if seg.len() >= 4
                    && seg.len() <= 100
                    && self.institution_re.is_match(seg)
                    && !self.degree_rules.iter().any(|r| r.regex.is_match(seg))
                {
                    let cleaned = self
                        .year_re
                        .replace_all(seg, "")
                        .trim()
                        .trim_matches(|c: char| matches!(c, '-' | '–' | '(' | ')' | ','))
                        .trim()
                        .to_string();
                    if cleaned.len() >= 4 {
                        return Some(cleaned);
                    }
                }
            }
        }
        None
    }
}

fn dedup_and_sort_educations(entries: Vec<EducationEntry>) -> Vec<EducationEntry> {
    let mut by_key: HashMap<(String, String), EducationEntry> = HashMap::new();

    for entry in entries {
        let key = (
            entry.level.to_lowercase(),
            entry
                .specialization
                .as_deref()
                .unwrap_or("")
                .to_lowercase(),
        );

        by_key
            .entry(key)
            .and_modify(|existing| {
                if existing.institution.is_none() {
                    existing.institution = entry.institution.clone();
                }
                if existing.graduation_year.is_none() {
                    existing.graduation_year = entry.graduation_year;
                }
            })
            .or_insert(entry);
    }

    // If a degree level has an entry WITH a specialization, drop the generic entry without one.
    let levels_with_spec: std::collections::HashSet<String> = by_key
        .keys()
        .filter(|(_, spec)| !spec.is_empty())
        .map(|(lvl, _)| lvl.clone())
        .collect();

    let mut result: Vec<EducationEntry> = by_key
        .into_iter()
        .filter(|((lvl, spec), _)| !spec.is_empty() || !levels_with_spec.contains(lvl))
        .map(|(_, v)| v)
        .collect();

    result.sort_by(|a, b| {
        b.rank
            .cmp(&a.rank)
            .then_with(|| b.graduation_year.cmp(&a.graduation_year))
            .then_with(|| a.canonical.cmp(&b.canonical))
    });

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::resume::segment_resume;

    #[test]
    fn extracts_all_ranked_educations_with_institution_and_year() {
        let db = EducationDatabase::global();
        let text = "\
Jane Doe
jane@example.com

Education
MBA in Finance & HR, IIM Bangalore, 2022
B.Tech in Computer Science, Anna University, 2018 - 2020
";
        let sections = segment_resume(text);
        let edus = db.extract_educations(text, &sections);

        assert_eq!(edus.len(), 2);
        assert_eq!(edus[0].level, "MBA");
        assert_eq!(edus[0].specialization.as_deref(), Some("Finance & HR"));
        assert_eq!(edus[0].graduation_year, Some(2022));
        assert_eq!(edus[0].canonical, "MBA in Finance & HR");

        assert_eq!(edus[1].level, "B.Tech");
        assert_eq!(edus[1].specialization.as_deref(), Some("Computer Science"));
        assert_eq!(edus[1].institution.as_deref(), Some("Anna University"));
        assert_eq!(edus[1].graduation_year, Some(2020));
    }

    #[test]
    fn deduplicates_and_guards_against_lone_verbs() {
        let db = EducationDatabase::global();
        let text = "\
Summary
I will be a great asset to the team. Please give me an opportunity.

Education
B.E. in Mechanical Engineering, 2019
B.E.
";
        let sections = segment_resume(text);
        let edus = db.extract_educations(text, &sections);

        assert_eq!(edus.len(), 1);
        assert_eq!(edus[0].level, "B.E.");
        assert_eq!(
            edus[0].specialization.as_deref(),
            Some("Mechanical Engineering")
        );
        assert_eq!(edus[0].graduation_year, Some(2019));
    }
}
