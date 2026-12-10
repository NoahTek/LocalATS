use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

use super::ResumeSections;
use crate::services::skills::{CustomSkillAlias, SkillCategory, SkillTaxonomy};

/// Extract non-LinkedIn profile and portfolio URLs (GitHub, GitLab, personal sites, etc.).
pub fn extract_links(raw_text: &str, sections: &ResumeSections) -> Vec<String> {
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    let url_re = URL_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:https?://[^\s<>()\[\],;]+|(?:www\.)?(?:github\.com|gitlab\.com|bitbucket\.org|stackoverflow\.com/users|kaggle\.com|behance\.net|dribbble\.com)/[a-zA-Z0-9_./-]+)",
        )
        .expect("valid url regex")
    });

    let mut seen = HashSet::new();
    let mut links = Vec::new();

    let mut collect_from = |line: &str| {
        for m in url_re.find_iter(line) {
            let raw = m
                .as_str()
                .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | ']' | '>'));
            let lower = raw.to_lowercase();

            if lower.contains("linkedin.com")
                || lower.contains("w3.org")
                || lower.contains("schema.org")
                || lower.ends_with(".png")
                || lower.ends_with(".jpg")
                || lower.ends_with(".jpeg")
                || lower.ends_with(".svg")
            {
                continue;
            }

            let normalized = if lower.starts_with("http://") || lower.starts_with("https://") {
                raw.to_string()
            } else {
                format!("https://{raw}")
            };

            if seen.insert(normalized.to_lowercase()) {
                links.push(normalized);
            }
        }
    };

    for line in sections.header.iter().chain(sections.personal.iter()) {
        collect_from(line);
    }
    drop(collect_from);
    if links.is_empty() {
        let mut collect_fallback = |line: &str| {
            for m in url_re.find_iter(line) {
                let raw = m
                    .as_str()
                    .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | ']' | '>'));
                let lower = raw.to_lowercase();
                if lower.contains("linkedin.com")
                    || lower.contains("w3.org")
                    || lower.contains("schema.org")
                    || lower.ends_with(".png")
                    || lower.ends_with(".jpg")
                    || lower.ends_with(".jpeg")
                    || lower.ends_with(".svg")
                {
                    continue;
                }
                let normalized = if lower.starts_with("http://") || lower.starts_with("https://") {
                    raw.to_string()
                } else {
                    format!("https://{raw}")
                };
                if seen.insert(normalized.to_lowercase()) {
                    links.push(normalized);
                }
            }
        };
        for line in raw_text.lines() {
            collect_fallback(line);
        }
    }

    links
}

/// Extract certifications from both `SkillTaxonomy` (`SkillCategory::Certification`)
/// and dedicated `Certifications` section lines.
pub fn extract_certifications(
    raw_text: &str,
    sections: &ResumeSections,
    custom_aliases: &[CustomSkillAlias],
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut certs = Vec::new();

    let taxonomy = SkillTaxonomy::global();
    for tag in taxonomy.extract_skills_with_aliases(raw_text, custom_aliases) {
        if let Some(entry) = taxonomy.lookup(&tag) {
            if entry.category == SkillCategory::Certification
                && seen.insert(entry.canonical.to_lowercase())
            {
                certs.push(entry.canonical.clone());
            }
        }
    }

    for line in &sections.certifications {
        for part in line.split(|c: char| {
            matches!(
                c,
                ',' | ';' | '|' | '•' | '·' | '\u{f0b7}' | '▪' | '▸' | '►' | '➢' | '●' | '○' | '❖' | '➤'
            )
        }) {
            let clean = part
                .trim()
                .trim_start_matches(|c: char| matches!(c, '-' | '*' | '—'))
                .trim();
            if clean.len() >= 3 && clean.len() <= 80 && seen.insert(clean.to_lowercase()) {
                certs.push(clean.to_string());
            }
        }
    }

    certs
}

/// Extract spoken languages from `sections.languages` or inline `"Languages:"` lines.
pub fn extract_languages(raw_text: &str, sections: &ResumeSections) -> Vec<String> {
    const KNOWN_LANGUAGES: &[&str] = &[
        "English",
        "Hindi",
        "Tamil",
        "Telugu",
        "Kannada",
        "Malayalam",
        "Marathi",
        "Gujarati",
        "Bengali",
        "Punjabi",
        "Urdu",
        "Odia",
        "Assamese",
        "Konkani",
        "Sanskrit",
        "Spanish",
        "French",
        "German",
        "Italian",
        "Portuguese",
        "Russian",
        "Mandarin",
        "Chinese",
        "Japanese",
        "Korean",
        "Arabic",
        "Dutch",
        "Swedish",
        "Turkish",
        "Vietnamese",
        "Thai",
        "Indonesian",
    ];

    let mut seen = HashSet::new();
    let mut result = Vec::new();

    let scan_text = |text: &str, seen: &mut HashSet<String>, result: &mut Vec<String>| {
        let lower = text.to_lowercase();
        for &lang in KNOWN_LANGUAGES {
            let lang_lower = lang.to_lowercase();
            let matched = lower
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| w == lang_lower);
            if matched && seen.insert(lang_lower) {
                result.push(lang.to_string());
            }
        }
    };

    for line in &sections.languages {
        scan_text(line, &mut seen, &mut result);
    }

    if result.is_empty() {
        for line in sections
            .personal
            .iter()
            .map(String::as_str)
            .chain(raw_text.lines())
        {
            let lower = line.trim().to_lowercase();
            if lower.starts_with("languages") || lower.starts_with("linguistic") {
                scan_text(line, &mut seen, &mut result);
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::resume::segment_resume;

    #[test]
    fn extracts_links_certifications_and_languages() {
        let text = "\
Jane Doe
https://linkedin.com/in/janedoe
github.com/janedoe | https://janedoe.dev

Certifications
AWS Certified Solutions Architect, PMP

Languages
English (Fluent), Tamil (Native), Hindi
";
        let sections = segment_resume(text);

        let links = extract_links(text, &sections);
        assert_eq!(
            links,
            vec![
                "https://github.com/janedoe".to_string(),
                "https://janedoe.dev".to_string()
            ]
        );

        let certs = extract_certifications(text, &sections, &[]);
        assert!(certs.iter().any(|c| c.contains("AWS")));
        assert!(certs.iter().any(|c| c == "PMP"));

        let langs = extract_languages(text, &sections);
        assert_eq!(langs, vec!["English", "Hindi", "Tamil"]);
    }
}
