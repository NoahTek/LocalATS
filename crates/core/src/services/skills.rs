use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const TAXONOMY_JSON: &str = include_str!("skills_taxonomy.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillCategory {
    HardSkill,
    SoftSkill,
    Certification,
    Domain,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SkillEntry {
    pub id: String,
    pub canonical: String,
    pub category: SkillCategory,
    pub aliases: Vec<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub required_context: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomSkillAlias {
    pub surface_form: String,
    pub canonical_name: String,
    pub category: SkillCategory,
}

impl SkillCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            SkillCategory::HardSkill => "hard_skill",
            SkillCategory::SoftSkill => "soft_skill",
            SkillCategory::Certification => "certification",
            SkillCategory::Domain => "domain",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "soft_skill" => SkillCategory::SoftSkill,
            "certification" => SkillCategory::Certification,
            "domain" => SkillCategory::Domain,
            _ => SkillCategory::HardSkill,
        }
    }
}

/// Bundled occupational skill taxonomy mapping surface forms (aliases, acronyms,
/// variants) to canonical normalized skill entries.
pub struct SkillTaxonomy {
    entries: Vec<SkillEntry>,
    exact_map: HashMap<String, usize>,
    lower_map: HashMap<String, usize>,
}

impl SkillTaxonomy {
    /// Returns the lazily initialized global skill taxonomy.
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<SkillTaxonomy> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            Self::from_json(TAXONOMY_JSON).expect("bundled skills_taxonomy.json must be valid")
        })
    }

    /// Builds a taxonomy index from a JSON array of [`SkillEntry`] items.
    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        let entries: Vec<SkillEntry> = serde_json::from_str(raw)?;
        let mut exact_map = HashMap::new();
        let mut lower_map = HashMap::new();

        for (idx, entry) in entries.iter().enumerate() {
            if entry.case_sensitive {
                exact_map.entry(entry.canonical.clone()).or_insert(idx);
            } else {
                lower_map
                    .entry(entry.canonical.to_lowercase())
                    .or_insert(idx);
            }

            for alias in &entry.aliases {
                let trimmed = alias.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if entry.case_sensitive {
                    exact_map.entry(trimmed.to_string()).or_insert(idx);
                } else {
                    lower_map.entry(trimmed.to_lowercase()).or_insert(idx);
                }
            }
        }

        Ok(Self {
            entries,
            exact_map,
            lower_map,
        })
    }

    /// Returns all canonical skill entries in the taxonomy.
    pub fn entries(&self) -> &[SkillEntry] {
        &self.entries
    }

    /// Looks up a surface form in the taxonomy, checking case-sensitive entries
    /// first and then case-insensitive entries.
    pub fn lookup(&self, surface_form: &str) -> Option<&SkillEntry> {
        let trimmed = surface_form.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(&idx) = self.exact_map.get(trimmed) {
            return self.entries.get(idx);
        }
        let lower = trimmed.to_lowercase();
        self.lower_map
            .get(&lower)
            .and_then(|&idx| self.entries.get(idx))
    }

    /// Extracts and normalizes skills from resume text using n-gram matching,
    /// dedicated Skills section detection, and context-based disambiguation.
    pub fn extract_skills(&self, text: &str) -> Vec<String> {
        self.extract_skills_with_aliases(text, &[])
    }

    /// Extracts and normalizes skills from resume text, merging bundled
    /// taxonomy entries with recruiter-defined custom aliases.
    pub fn extract_skills_with_aliases(
        &self,
        text: &str,
        custom_aliases: &[CustomSkillAlias],
    ) -> Vec<String> {
        #[derive(Default)]
        struct MatchStats {
            count: usize,
            in_skills_section: bool,
        }

        let mut custom_map: HashMap<String, &str> = HashMap::new();
        for alias in custom_aliases {
            let sf = alias.surface_form.trim().to_lowercase();
            if !sf.is_empty() && !alias.canonical_name.trim().is_empty() {
                custom_map.insert(sf, alias.canonical_name.trim());
            }
        }

        let mut stats: HashMap<usize, MatchStats> = HashMap::new();
        let mut custom_stats: HashMap<String, MatchStats> = HashMap::new();

        // 1. Full-text n-gram matching (1-gram, 2-gram, 3-gram)
        let tokens = tokenize_preserving_skills(text);
        self.match_ngrams(
            &tokens,
            false,
            &custom_map,
            &mut |idx, in_section| {
                let entry = stats.entry(idx).or_default();
                entry.count += 1;
                entry.in_skills_section |= in_section;
            },
            &mut |canonical, in_section| {
                let entry = custom_stats.entry(canonical.to_string()).or_default();
                entry.count += 1;
                entry.in_skills_section |= in_section;
            },
        );

        // 2. Section-targeted extraction for dedicated Skills sections
        for section_line in extract_skills_section_lines(text) {
            let sec_tokens = tokenize_preserving_skills(&section_line);
            self.match_ngrams(
                &sec_tokens,
                true,
                &custom_map,
                &mut |idx, in_section| {
                    let entry = stats.entry(idx).or_default();
                    entry.count += 1;
                    entry.in_skills_section |= in_section;
                },
                &mut |canonical, in_section| {
                    let entry = custom_stats.entry(canonical.to_string()).or_default();
                    entry.count += 1;
                    entry.in_skills_section |= in_section;
                },
            );

            // Open-vocabulary fallback for comma/bullet-delimited items in Skills sections
            for raw_item in section_line.split(|c: char| matches!(c, ',' | '|' | ';' | '•' | '·' | '\u{f0b7}' | '▪' | '▸' | '►' | '➢' | '●' | '○' | '❖' | '➤')) {
                let mut cleaned = raw_item
                    .trim()
                    .trim_start_matches(|c: char| {
                        matches!(c, '-' | '*' | '•' | '·' | '\u{f0b7}' | '▪' | '▸' | '►' | '➢' | '●' | '○' | '❖' | '➤')
                    })
                    .trim();
                if let Some((prefix, rest)) = cleaned.split_once(':') {
                    let p_lower = prefix.trim().to_lowercase();
                    if matches!(
                        p_lower.as_str(),
                        "technical skills" | "soft skills" | "skills" | "packages" | "operating systems" | "tools"
                    ) {
                        cleaned = rest.trim();
                    } else {
                        continue;
                    }
                }
                if cleaned.is_empty() {
                    continue;
                }
                if custom_map.contains_key(&cleaned.to_lowercase())
                    || self.lookup_index(cleaned).is_some()
                {
                    continue;
                }
                if is_valid_open_vocab_skill(cleaned) {
                    let display = format_open_vocab_skill(cleaned);
                    let entry = custom_stats.entry(display).or_default();
                    entry.count += 1;
                    entry.in_skills_section = true;
                }
            }
        }

        // 3. Context-based disambiguation for polysemous skills
        let lower_text = text.to_lowercase();
        let matched_ids: HashSet<&str> = stats
            .keys()
            .filter_map(|&idx| self.entries.get(idx).map(|e| e.id.as_str()))
            .collect();

        let mut combined: HashMap<String, MatchStats> = HashMap::new();
        for (idx, st) in stats {
            let Some(entry) = self.entries.get(idx) else {
                continue;
            };
            if !entry.required_context.is_empty() {
                let has_context = entry.required_context.iter().any(|ctx| {
                    let ctx_lower = ctx.to_lowercase();
                    matched_ids.contains(ctx_lower.as_str())
                        || contains_context_term(&lower_text, &ctx_lower)
                });
                if !has_context {
                    continue;
                }
            }
            let agg = combined.entry(entry.canonical.clone()).or_default();
            agg.count += st.count;
            agg.in_skills_section |= st.in_skills_section;
        }

        for (canonical, st) in custom_stats {
            let agg = combined.entry(canonical).or_default();
            agg.count += st.count;
            agg.in_skills_section |= st.in_skills_section;
        }

        // 4. Rank by (in_skills_section DESC, count DESC, canonical ASC)
        let mut results: Vec<(String, MatchStats)> = combined.into_iter().collect();
        results.sort_by(|(a, sa), (b, sb)| {
            sb.in_skills_section
                .cmp(&sa.in_skills_section)
                .then_with(|| sb.count.cmp(&sa.count))
                .then_with(|| a.cmp(b))
        });

        results.into_iter().map(|(c, _)| c).collect()
    }

    fn match_ngrams<F, C>(
        &self,
        tokens: &[String],
        in_section: bool,
        custom_map: &HashMap<String, &str>,
        on_match: &mut F,
        on_custom: &mut C,
    ) where
        F: FnMut(usize, bool),
        C: FnMut(&str, bool),
    {
        for i in 0..tokens.len() {
            for n in 1..=3 {
                if i + n > tokens.len() {
                    break;
                }
                let gram = if n == 1 {
                    tokens[i].clone()
                } else {
                    tokens[i..i + n].join(" ")
                };
                if let Some(&canonical) = custom_map.get(&gram.to_lowercase()) {
                    on_custom(canonical, in_section);
                } else if let Some(idx) = self.lookup_index(&gram) {
                    on_match(idx, in_section);
                }
            }
        }
    }

    fn lookup_index(&self, surface_form: &str) -> Option<usize> {
        let trimmed = surface_form.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(&idx) = self.exact_map.get(trimmed) {
            return Some(idx);
        }
        let lower = trimmed.to_lowercase();
        self.lower_map.get(&lower).copied()
    }
}

/// Normalizes a single manually entered or extracted skill tag against the
/// global taxonomy, returning the canonical name if known.
pub fn normalize_skill_tag(raw: &str) -> String {
    normalize_skill_tag_with_aliases(raw, &[])
}

/// Normalizes a single skill tag checking custom aliases first, then the global taxonomy.
pub fn normalize_skill_tag_with_aliases(
    raw: &str,
    custom_aliases: &[CustomSkillAlias],
) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    if let Some(alias) = custom_aliases
        .iter()
        .find(|a| a.surface_form.trim().to_lowercase() == lower)
    {
        return alias.canonical_name.trim().to_string();
    }
    SkillTaxonomy::global()
        .lookup(trimmed)
        .map(|e| e.canonical.clone())
        .unwrap_or_else(|| trimmed.to_string())
}

/// Splits a comma-separated tag list, normalizes each tag against the global
/// taxonomy, and deduplicates while preserving order.
pub fn normalize_tag_list(raw: &str) -> Vec<String> {
    normalize_tag_list_with_aliases(raw, &[])
}

/// Splits a comma-separated tag list, normalizes each tag using custom aliases
/// and the global taxonomy, and deduplicates while preserving order.
pub fn normalize_tag_list_with_aliases(
    raw: &str,
    custom_aliases: &[CustomSkillAlias],
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for part in raw.split(',') {
        let norm = normalize_skill_tag_with_aliases(part, custom_aliases);
        if norm.is_empty() {
            continue;
        }
        let key = norm.to_lowercase();
        if seen.insert(key) {
            out.push(norm);
        }
    }
    out
}

fn tokenize_preserving_skills(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';' | ':' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | '|' | '•' | '·'
                    | '—' | '–' | '!' | '?'
            )
    }) {
        let mut s = raw.trim();
        if s.is_empty() {
            continue;
        }
        // Trim trailing periods unless it's something like ".net"
        while s.ends_with('.') && s.len() > 1 {
            s = &s[..s.len() - 1];
        }
        // Trim leading periods unless it's ".net" / ".net..."
        if s.starts_with('.') && !s.to_lowercase().starts_with(".net") {
            s = s.trim_start_matches('.');
        }
        if !s.is_empty() {
            tokens.push(s.to_string());
        }
    }
    tokens
}

fn contains_context_term(lower_text: &str, term: &str) -> bool {
    if term.contains(' ') || term.contains('+') || term.contains('#') {
        return lower_text.contains(term);
    }
    // Check word-boundary-like match for single-word context terms
    for (idx, _) in lower_text.match_indices(term) {
        let before_ok = idx == 0
            || !lower_text[..idx]
                .chars()
                .next_back()
                .map(|c| c.is_alphanumeric())
                .unwrap_or(false);
        let after_idx = idx + term.len();
        let after_ok = after_idx == lower_text.len()
            || !lower_text[after_idx..]
                .chars()
                .next()
                .map(|c| c.is_alphanumeric())
                .unwrap_or(false);
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

fn extract_skills_section_lines(text: &str) -> Vec<String> {
    const SKILL_HEADERS: &[&str] = &[
        "skills",
        "key skills",
        "technical skills",
        "technical proficiency",
        "core competencies",
        "competencies",
        "areas of expertise",
    ];
    const STOP_HEADERS: &[&str] = &[
        "experience",
        "work experience",
        "professional experience",
        "work history",
        "employment",
        "education",
        "academic qualification",
        "academic details",
        "projects",
        "summary",
        "objective",
        "career objective",
        "certifications",
        "achievements",
        "declaration",
        "personal details",
        "personal information",
        "personal profile",
        "personal vitae",
        "languages",
        "linguistic abilities",
        "extra-curricular activities",
        "extracurricular activities",
        "hobbies",
        "interests",
        "references",
    ];

    let mut lines = Vec::new();
    let mut in_section = false;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            in_section = false;
            continue;
        }
        let lower = trimmed.to_lowercase();

        // Inline header, e.g. "Key Skills: Rust, Python, Go"
        if let Some((head, rest)) = lower.split_once(':') {
            let head_clean = head.trim();
            if SKILL_HEADERS.contains(&head_clean) {
                let orig_rest = trimmed.split_once(':').map(|(_, r)| r.trim()).unwrap_or("");
                if !orig_rest.is_empty() {
                    lines.push(orig_rest.to_string());
                }
                in_section = orig_rest.is_empty();
                continue;
            }
            if STOP_HEADERS.contains(&head_clean) {
                in_section = false;
                continue;
            }
            let _ = rest;
        }

        let clean_header = lower.trim_end_matches(':').trim();
        if SKILL_HEADERS.contains(&clean_header) {
            in_section = true;
            continue;
        }
        if STOP_HEADERS.contains(&clean_header) {
            in_section = false;
            continue;
        }

        if in_section {
            lines.push(trimmed.to_string());
        }
    }

    lines
}

fn is_valid_open_vocab_skill(s: &str) -> bool {
    let len = s.chars().count();
    if !(2..=36).contains(&len) {
        return false;
    }
    if s.ends_with('.') || s.contains(". ") {
        return false;
    }
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.is_empty() || words.len() > 3 {
        return false;
    }
    if !s.chars().any(|c| c.is_alphabetic()) {
        return false;
    }
    if s.contains(':') || s.contains('(') || s.contains(')') {
        return false;
    }
    // Reject tokens with 2+ consecutive digits (PIN codes, years, page numbers, scores)
    let mut digit_run = 0;
    for c in s.chars() {
        if c.is_ascii_digit() {
            digit_run += 1;
            if digit_run >= 2 {
                return false;
            }
        } else {
            digit_run = 0;
        }
    }
    let lower = s.to_lowercase();
    if lower.contains('@')
        || lower.contains("http")
        || lower.contains("www.")
        || lower.contains("://")
        || lower.contains(" ltd")
        || lower.contains(" pvt")
        || lower.contains("university")
        || lower.contains("college")
        || lower.contains("school")
        || lower.contains("institute")
        || lower.contains("score")
    {
        return false;
    }
    // Reject prose starters
    if let Some(first) = words.first() {
        let first_l = first.to_lowercase();
        if matches!(
            first_l.as_str(),
            "a" | "an"
                | "the"
                | "and"
                | "or"
                | "with"
                | "such"
                | "within"
                | "including"
                | "page"
                | "good"
                | "sound"
                | "prior"
                | "ability"
                | "willingness"
                | "affiliated"
                | "highly"
                | "punctual"
        ) {
            return false;
        }
    }
    // Reject dangling connectors
    if let Some(last) = words.last() {
        let last_l = last.to_lowercase();
        if matches!(
            last_l.as_str(),
            "and" | "or" | "&" | "of" | "to" | "in" | "for" | "with" | "the" | "a"
        ) {
            return false;
        }
    }
    const NOISE: &[&str] = &[
        "none",
        "nil",
        "n/a",
        "na",
        "not mentioned",
        "etc",
        "and",
        "or",
        "skills",
        "key skills",
        "technical skills",
        "good with team",
        "team",
        "basic",
        "knowledge",
        "experience",
        "years",
        "critical",
        "responsible",
        "independent",
        "talented",
        "professional",
        "young",
        "growth oriented",
        "debt",
        "funds",
        "word",
        "english",
        "hindi",
        "marathi",
        "gujarati",
        "marwadi",
        "tamil",
        "telugu",
        "kannada",
        "malayalam",
        "bengali",
        "punjabi",
    ];
    !NOISE.contains(&lower.as_str())
}

fn format_open_vocab_skill(s: &str) -> String {
    // Preserve mixed/upper-case (e.g. "NISM", "TallyPrime"); capitalize first letter if all-lowercase
    if s.chars().any(|c| c.is_uppercase()) {
        s.to_string()
    } else {
        let mut chars = s.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_bundled_taxonomy_loads_and_has_unique_ids() {
        let taxonomy = SkillTaxonomy::global();
        assert!(!taxonomy.entries().is_empty());

        let mut ids = HashSet::new();
        for entry in taxonomy.entries() {
            assert!(
                ids.insert(&entry.id),
                "duplicate skill id in taxonomy: {}",
                entry.id
            );
            assert!(
                !entry.canonical.trim().is_empty(),
                "empty canonical name for {}",
                entry.id
            );
        }
    }

    #[test]
    fn test_taxonomy_surface_form_normalization() {
        let taxonomy = SkillTaxonomy::global();

        assert_eq!(
            taxonomy.lookup("golang").map(|e| e.canonical.as_str()),
            Some("Go")
        );
        assert_eq!(
            taxonomy.lookup("Go").map(|e| e.canonical.as_str()),
            Some("Go")
        );
        // Case-sensitive "Go" should not match lowercase "go"
        assert_eq!(taxonomy.lookup("go"), None);

        assert_eq!(
            taxonomy.lookup("postgres").map(|e| e.canonical.as_str()),
            Some("PostgreSQL")
        );
        assert_eq!(
            taxonomy.lookup("k8s").map(|e| e.canonical.as_str()),
            Some("Kubernetes")
        );
        assert_eq!(
            taxonomy.lookup("React.js").map(|e| e.canonical.as_str()),
            Some("React")
        );
    }

    #[test]
    fn test_extract_skills_normalizes_and_deduplicates() {
        let taxonomy = SkillTaxonomy::global();
        let text = "Backend engineer using Golang, Go, Postgres, ReactJS, k8s, and Docker.";
        let skills = taxonomy.extract_skills(text);

        assert_eq!(skills.iter().filter(|s| s.as_str() == "Go").count(), 1);
        assert!(skills.contains(&"PostgreSQL".to_string()));
        assert!(skills.contains(&"React".to_string()));
        assert!(skills.contains(&"Kubernetes".to_string()));
        assert!(skills.contains(&"Docker".to_string()));
    }

    #[test]
    fn test_extract_skills_suppresses_polysemous_false_positives() {
        let taxonomy = SkillTaxonomy::global();
        let non_tech = "Sales lead good with go to market, removing rust on the car, and reaching the apex of retail.";
        let skills = taxonomy.extract_skills(non_tech);

        assert!(!skills.contains(&"Go".to_string()));
        assert!(!skills.contains(&"Rust".to_string()));
        assert!(!skills.contains(&"Apex".to_string()));
        assert!(skills.contains(&"Go-to-Market".to_string()));
    }

    #[test]
    fn test_extract_skills_special_tokens_and_sections() {
        let taxonomy = SkillTaxonomy::global();
        let text = "\
Summary:
Experienced engineer.

Technical Skills:
C++, C#, ASP.NET, Node.js, Next.js

Experience:
Built APIs.
";
        let skills = taxonomy.extract_skills(text);
        assert!(skills.contains(&"C++".to_string()));
        assert!(skills.contains(&"C#".to_string()));
        assert!(skills.contains(&".NET".to_string()));
        assert!(skills.contains(&"Node.js".to_string()));
        assert!(skills.contains(&"Next.js".to_string()));
    }

    #[test]
    fn test_custom_aliases_and_tag_list_normalization() {
        let taxonomy = SkillTaxonomy::global();
        let aliases = vec![CustomSkillAlias {
            surface_form: "tally prime".to_string(),
            canonical_name: "TallyPrime".to_string(),
            category: SkillCategory::HardSkill,
        }];

        let skills = taxonomy.extract_skills_with_aliases(
            "Key Skills: Tally Prime, gst, postgres",
            &aliases,
        );
        assert!(skills.contains(&"TallyPrime".to_string()));
        assert!(skills.contains(&"Accounting".to_string()));
        assert!(skills.contains(&"PostgreSQL".to_string()));

        let norm = normalize_tag_list_with_aliases("postgres, PostgreSQL, tally prime, ReactJS", &aliases);
        assert_eq!(norm, vec!["PostgreSQL", "TallyPrime", "React"]);
    }
}
