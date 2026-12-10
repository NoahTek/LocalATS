use std::sync::OnceLock;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::models::{CandidateProfile, CandidateResume};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedResume {
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub educations: Vec<EducationEntry>,
    #[serde(default)]
    pub experiences: Vec<ExperienceEntry>,
    #[serde(default)]
    pub total_experience_years: Option<f32>,
    #[serde(default)]
    pub additional_links: Vec<String>,
    #[serde(default)]
    pub certifications: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub audit_flags: Vec<AuditFlag>,
    pub tags: Vec<String>,
    pub raw_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumePreviewItem {
    pub id: String,
    pub staged_path: String,
    pub file_name: String,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub highest_education: Option<String>,
    #[serde(default)]
    pub educations: Vec<EducationEntry>,
    #[serde(default)]
    pub experiences: Vec<ExperienceEntry>,
    #[serde(default)]
    pub total_experience_years: Option<f32>,
    #[serde(default)]
    pub additional_links: Vec<String>,
    #[serde(default)]
    pub certifications: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub audit_flags: Vec<AuditFlag>,
    pub tags: String,
    pub raw_text: String,
    pub raw_text_len: usize,
    pub parse_method: String,
    pub status: String, // "ready" | "duplicate" | "missing_email" | "error"
    pub duplicate_candidate_id: Option<i64>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewIngestResult {
    pub items: Vec<ResumePreviewItem>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitResumeItem {
    pub staged_path: String,
    pub file_name: String,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub highest_education: Option<String>,
    #[serde(default)]
    pub educations: Vec<EducationEntry>,
    #[serde(default)]
    pub experiences: Vec<ExperienceEntry>,
    #[serde(default)]
    pub total_experience_years: Option<f32>,
    #[serde(default)]
    pub additional_links: Vec<String>,
    #[serde(default)]
    pub certifications: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    pub tags: Option<String>,
    pub update_if_duplicate: bool,
    #[serde(default)]
    pub raw_text: Option<String>,
    #[serde(default)]
    pub parse_method: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestedCandidateRecord {
    pub profile: CandidateProfile,
    pub resume: CandidateResume,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitIngestResult {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub submitted: usize,
    pub ingested: Vec<IngestedCandidateRecord>,
    pub errors: Vec<String>,
}

macro_rules! re {
    ($pat:expr) => {{
        static CELL: OnceLock<Regex> = OnceLock::new();
        CELL.get_or_init(|| Regex::new($pat).expect("static regex must be valid"))
    }};
}

/// Normalize technical tokens that FTS tokenizers drop or split (e.g., C++, C#, .NET, Node.js).
/// Both stored FTS text and search queries pass through this so they always match consistently.
pub fn normalize_for_search(text: &str) -> String {
    let re_cpp = re!(r"(?i)\bc ?\+\+");
    let re_csharp = re!(r"(?i)\bc ?#");
    let re_fsharp = re!(r"(?i)\bf ?#");
    let re_prefix_net = re!(r"(?i)\b(asp|ado|vb)\.net\b");
    let re_bare_net = re!(r"(?i)(^|[\s,;(/])\.net\b");
    let re_dot_js = re!(r"(?i)\b([a-z][a-z0-9]*)\.js\b");

    let s = re_cpp.replace_all(text, "cplusplus");
    let s = re_csharp.replace_all(&s, "csharp");
    let s = re_fsharp.replace_all(&s, "fsharp");
    let s = re_prefix_net.replace_all(&s, "$1 dotnet");
    let s = re_bare_net.replace_all(&s, "${1}dotnet");
    let s = re_dot_js.replace_all(&s, "$1 ${1}js");
    s.into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OcrEngine {
    OcriaNano,
    Tesseract,
    IndraOcr,
    Off,
}

impl OcrEngine {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "indra-ocr" | "indra" => Self::IndraOcr,
            "tesseract" => Self::Tesseract,
            "off" | "none" | "disabled" => Self::Off,
            _ => Self::OcriaNano,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OcriaNano => "ocria-nano",
            Self::Tesseract => "tesseract",
            Self::IndraOcr => "indra-ocr",
            Self::Off => "off",
        }
    }

    pub fn from_env() -> Self {
        std::env::var("LOCALATS_OCR_ENGINE")
            .ok()
            .map(|v| Self::from_str_lossy(&v))
            .unwrap_or(Self::OcriaNano)
    }
}

pub fn resolve_ocr_engine(db: &Database) -> OcrEngine {
    if let Ok(Some(val)) = db.get_setting("ocr_engine") {
        if !val.trim().is_empty() {
            return OcrEngine::from_str_lossy(&val);
        }
    }
    OcrEngine::from_env()
}

mod audit;
mod education;
mod experience;
mod extract;
mod extras;
mod ingest;
mod location;
mod parse;
mod sections;

pub use audit::*;
pub use education::*;
pub use experience::*;
pub use extract::*;
pub use extras::*;
pub use ingest::*;
pub use location::*;
pub use parse::*;
pub use sections::*;
