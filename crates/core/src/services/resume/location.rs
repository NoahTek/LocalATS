use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::ResumeSections;

const GEO_JSON: &str = include_str!("../geo_locations.json");

#[derive(Debug, Clone, Deserialize)]
struct GeoData {
    entries: Vec<GeoEntryRaw>,
    #[serde(default)]
    protected_names: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GeoEntryRaw {
    city_or_district: String,
    state: String,
    #[serde(default)]
    aliases: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LocationEntry {
    pub city_or_district: String,
    pub state: String,
}

impl LocationEntry {
    pub fn canonical(&self) -> String {
        match (self.city_or_district.is_empty(), self.state.is_empty()) {
            (true, true) => String::new(),
            (true, false) => self.state.clone(),
            (false, true) => self.city_or_district.clone(),
            (false, false) => format!("{}, {}", self.city_or_district, self.state),
        }
    }
}

struct CompiledAlias {
    token: String,
    regex: Regex,
    entry: LocationEntry,
}

pub struct LocationDatabase {
    aliases: Vec<CompiledAlias>,
    token_map: HashMap<String, LocationEntry>,
    protected_names: HashSet<String>,
    state_fallbacks: Vec<(String, Regex)>,
}

impl LocationDatabase {
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<LocationDatabase> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            Self::from_json(GEO_JSON).expect("bundled geo_locations.json must be valid")
        })
    }

    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        let data: GeoData = serde_json::from_str(raw)?;
        let mut token_map: HashMap<String, LocationEntry> = HashMap::new();

        for raw_entry in data.entries {
            let entry = LocationEntry {
                city_or_district: raw_entry.city_or_district.clone(),
                state: raw_entry.state.clone(),
            };
            let city_key = raw_entry.city_or_district.trim().to_lowercase();
            if !city_key.is_empty() {
                token_map.entry(city_key).or_insert_with(|| entry.clone());
            }
            for alias in raw_entry.aliases {
                let key = alias.trim().to_lowercase();
                if !key.is_empty() {
                    token_map.entry(key).or_insert_with(|| entry.clone());
                }
            }
        }

        // Sort longest-first so multi-word aliases ("navi mumbai", "greater noida")
        // always beat shorter tokens ("mumbai", "noida").
        let mut keys: Vec<(String, LocationEntry)> = token_map
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        keys.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

        let aliases = keys
            .into_iter()
            .filter_map(|(token, entry)| {
                let pat = format!(r"(?i)\b{}\b", regex::escape(&token));
                Regex::new(&pat).ok().map(|regex| CompiledAlias {
                    token,
                    regex,
                    entry,
                })
            })
            .collect();

        let protected_names: HashSet<String> = data
            .protected_names
            .into_iter()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        let state_names = [
            "Tamil Nadu",
            "Tamilnadu",
            "Maharashtra",
            "Gujarat",
            "Karnataka",
            "Telangana",
            "Andhra Pradesh",
            "Rajasthan",
            "Kerala",
            "Madhya Pradesh",
            "Uttar Pradesh",
            "West Bengal",
            "Punjab",
            "Haryana",
            "Delhi",
            "Bihar",
            "Odisha",
        ];
        let state_fallbacks = state_names
            .into_iter()
            .filter_map(|st| {
                let pat = format!(r"(?i)\b{}\b", regex::escape(st));
                Regex::new(&pat).ok().map(|re| (st.to_string(), re))
            })
            .collect();

        Ok(Self {
            aliases,
            token_map,
            protected_names,
            state_fallbacks,
        })
    }

    /// Checks if a single word matches a geographic entity, ignoring protected personal names.
    pub fn is_location_token(&self, word: &str) -> bool {
        let lower = word
            .trim()
            .trim_matches(|c: char| {
                matches!(
                    c,
                    ' ' | '\t'
                        | '\r'
                        | '\n'
                        | ','
                        | '.'
                        | '-'
                        | '–'
                        | '—'
                        | ':'
                        | '•'
                        | '*'
                        | '"'
                        | '\''
                        | '|'
                )
            })
            .to_lowercase();
        if lower.len() < 3 || self.protected_names.contains(&lower) {
            return false;
        }
        self.token_map.contains_key(&lower)
    }

    /// Extract canonical location using section-scoped priority:
    /// 1. `sections.header` (skipping protected tokens on candidate name lines)
    /// 2. `sections.personal` (Address / Personal Details)
    /// 3. Remaining non-experience/non-education sections, then full `raw_text`
    /// 4. State-only fallback
    pub fn find_location(
        &self,
        raw_text: &str,
        sections: &ResumeSections,
        candidate_first_name: &str,
        candidate_last_name: &str,
    ) -> Option<String> {
        let first_lower = candidate_first_name.trim().to_lowercase();
        let last_lower = candidate_last_name.trim().to_lowercase();

        // Priority 1: Header block
        for line in sections.header.iter().take(12) {
            let line_lower = line.to_lowercase();
            let is_name_line = (!first_lower.is_empty() && line_lower.contains(&first_lower))
                || (!last_lower.is_empty() && line_lower.contains(&last_lower));

            if let Some(loc) = self.match_line(line, is_name_line) {
                return Some(loc);
            }
        }

        // Priority 2: Personal / Address section
        for line in &sections.personal {
            if let Some(loc) = self.match_line(line, false) {
                return Some(loc);
            }
        }

        // Priority 3: Summary / Other / full raw_text fallback
        for line in sections.summary.iter().chain(sections.other.iter()) {
            if let Some(loc) = self.match_line(line, false) {
                return Some(loc);
            }
        }
        for line in raw_text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(loc) = self.match_line(trimmed, false) {
                return Some(loc);
            }
        }

        // Priority 4: State-only fallback
        for (state, re) in &self.state_fallbacks {
            if re.is_match(raw_text) {
                return Some(state.clone());
            }
        }

        None
    }

    fn match_line(&self, line: &str, guard_protected: bool) -> Option<String> {
        for alias in &self.aliases {
            if guard_protected && self.protected_names.contains(&alias.token) {
                continue;
            }
            if alias.regex.is_match(line) {
                let canon = alias.entry.canonical();
                if !canon.is_empty() {
                    return Some(canon);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::resume::segment_resume;

    #[test]
    fn extracts_canonical_location_from_header_and_aliases() {
        let db = LocationDatabase::global();
        let text = "\
Jane Doe
Bengaluru, India
jane@example.com
";
        let sections = segment_resume(text);
        let loc = db.find_location(text, &sections, "Jane", "Doe");
        assert_eq!(loc.as_deref(), Some("Bengaluru, Karnataka"));

        let text_alias = "\
Rahul Sharma
Navi Mumbai
rahul@example.com
";
        let sec_alias = segment_resume(text_alias);
        assert_eq!(
            db.find_location(text_alias, &sec_alias, "Rahul", "Sharma")
                .as_deref(),
            Some("Mumbai, Maharashtra")
        );
    }

    #[test]
    fn protects_personal_names_on_name_line() {
        let db = LocationDatabase::global();
        assert!(!db.is_location_token("Austin"));
        assert!(!db.is_location_token("Salem"));
        assert!(db.is_location_token("Pune"));

        let text = "\
Austin Mathew
austin@example.com
Seattle, WA
";
        let sections = segment_resume(text);
        let loc = db.find_location(text, &sections, "Austin", "Mathew");
        assert_eq!(loc.as_deref(), Some("Seattle, WA"));
    }

    #[test]
    fn falls_back_to_state_when_no_city_matches() {
        let db = LocationDatabase::global();
        let text = "\
Ravi Kumar
Somewhere in Kerala
ravi@example.com
";
        let sections = segment_resume(text);
        let loc = db.find_location(text, &sections, "Ravi", "Kumar");
        assert_eq!(loc.as_deref(), Some("Kerala"));
    }
}
