use std::collections::HashSet;

use super::{map_db_err, AtsError};
use crate::db::Database;
use crate::models::{CandidateSource, TagRecord};
use crate::services::skills::{self, CustomSkillAlias, SkillCategory, SkillTaxonomy};

pub fn list_sources(db: &Database) -> Result<Vec<CandidateSource>, AtsError> {
    db.list_candidate_sources().map_err(map_db_err)
}

pub fn create_source(db: &Database, label: &str) -> Result<CandidateSource, AtsError> {
    db.create_candidate_source(label).map_err(map_db_err)
}

pub fn update_source(db: &Database, id: &str, label: &str) -> Result<CandidateSource, AtsError> {
    db.update_candidate_source(id, label).map_err(map_db_err)
}

pub fn delete_source(db: &Database, id: &str) -> Result<(), AtsError> {
    db.delete_candidate_source(id).map_err(map_db_err)
}

pub fn list_tags(db: &Database) -> Result<Vec<TagRecord>, AtsError> {
    db.list_tags().map_err(map_db_err)
}

pub fn create_tag(db: &Database, name: &str) -> Result<TagRecord, AtsError> {
    db.create_tag(name).map_err(map_db_err)
}

pub fn update_tag(db: &Database, id: &str, name: &str) -> Result<TagRecord, AtsError> {
    db.update_tag(id, name).map_err(map_db_err)
}

pub fn delete_tag(db: &Database, id: &str) -> Result<(), AtsError> {
    db.delete_tag(id).map_err(map_db_err)
}

pub fn list_skill_aliases(db: &Database) -> Result<Vec<CustomSkillAlias>, AtsError> {
    db.list_skill_aliases().map_err(map_db_err)
}

pub fn upsert_skill_alias(
    db: &Database,
    surface_form: &str,
    canonical_name: &str,
    category: SkillCategory,
) -> Result<(), AtsError> {
    db.upsert_skill_alias(surface_form, canonical_name, category)
        .map_err(map_db_err)
}

pub fn delete_skill_alias(db: &Database, surface_form: &str) -> Result<bool, AtsError> {
    db.delete_skill_alias(surface_form).map_err(map_db_err)
}

/// Normalize raw skill strings and/or extract skills from text using the global taxonomy and custom aliases.
pub fn normalize_skills(
    db: &Database,
    skills: &[String],
    text: Option<&str>,
) -> Result<Vec<String>, AtsError> {
    let aliases = db.list_skill_aliases().map_err(map_db_err)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for raw in skills {
        for part in raw.split(',') {
            let norm = skills::normalize_skill_tag_with_aliases(part, &aliases);
            if norm.is_empty() {
                continue;
            }
            if seen.insert(norm.to_lowercase()) {
                out.push(norm);
            }
        }
    }

    if let Some(body) = text {
        if !body.trim().is_empty() {
            let extracted = SkillTaxonomy::global().extract_skills_with_aliases(body, &aliases);
            for norm in extracted {
                if seen.insert(norm.to_lowercase()) {
                    out.push(norm);
                }
            }
        }
    }

    Ok(out)
}

pub fn retag_all_candidates(db: &Database) -> Result<usize, AtsError> {
    db.retag_all_candidates().map_err(map_db_err)
}
