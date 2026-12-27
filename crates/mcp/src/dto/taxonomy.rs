use localats_core::models::{CandidateSource, TagRecord};
use localats_core::services::skills::CustomSkillAlias;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::common::{define_delete_response, SkillCategoryDto};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateSourceDto {
    pub id: String,
    pub key: String,
    pub label: String,
    pub is_default: bool,
    pub created_at: String,
}

impl From<CandidateSource> for CandidateSourceDto {
    fn from(v: CandidateSource) -> Self {
        Self {
            id: v.id,
            key: v.key,
            label: v.label,
            is_default: v.is_default,
            created_at: v.created_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TagRecordDto {
    pub id: String,
    pub name: String,
    pub candidate_count: i64,
    pub created_at: String,
}

impl From<TagRecord> for TagRecordDto {
    fn from(v: TagRecord) -> Self {
        Self {
            id: v.id,
            name: v.name,
            candidate_count: v.candidate_count,
            created_at: v.created_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CustomSkillAliasDto {
    pub surface_form: String,
    pub canonical_name: String,
    pub category: SkillCategoryDto,
}

impl From<CustomSkillAlias> for CustomSkillAliasDto {
    fn from(v: CustomSkillAlias) -> Self {
        Self {
            surface_form: v.surface_form,
            canonical_name: v.canonical_name,
            category: v.category.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListSourcesResponse {
    pub sources: Vec<CandidateSourceDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateSourceRequest {
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateSourceRequest {
    pub source_id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteSourceRequest {
    pub source_id: String,
}

define_delete_response!(DeleteSourceResponse, deleted_source_id);

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListTagsResponse {
    pub tags: Vec<TagRecordDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTagRequest {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateTagRequest {
    pub tag_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteTagRequest {
    pub tag_id: String,
}

define_delete_response!(DeleteTagResponse, deleted_tag_id);

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListSkillAliasesResponse {
    pub aliases: Vec<CustomSkillAliasDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpsertSkillAliasRequest {
    pub surface_form: String,
    pub canonical_name: String,
    #[schemars(description = "Skill category (default 'hard_skill').")]
    pub category: Option<SkillCategoryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteSkillAliasRequest {
    pub surface_form: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DeleteSkillAliasResponse {
    pub surface_form: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NormalizeSkillsRequest {
    #[schemars(description = "List of surface skill strings to normalize.")]
    pub skills: Option<Vec<String>>,
    #[schemars(
        description = "Free-form text (e.g. JD or CV excerpt) to extract canonical skills from."
    )]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NormalizeSkillsResponse {
    pub normalized_skills: Vec<String>,
    pub extracted_from_text: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RetagAllCandidatesResponse {
    pub updated: usize,
}
