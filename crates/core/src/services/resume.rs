use std::fs;
use std::path::{Path, PathBuf};
use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::Database;
use crate::models::{CandidateProfile, CandidateResume, NewCandidateProfile};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedResume {
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    pub tags: Vec<String>,
    pub raw_text: String,
}

/// Extract clean text from a PDF file
pub fn extract_text_from_pdf(path: &Path) -> Result<String> {
    let text = pdf_extract::extract_text(path)
        .with_context(|| format!("Failed to extract text from PDF at {:?}", path))?;
    Ok(clean_extracted_text(&text))
}

fn clean_extracted_text(text: &str) -> String {
    // Replace null bytes or irregular control characters while keeping newlines and tabs
    text.chars()
        .filter(|c| *c == '\n' || *c == '\r' || *c == '\t' || !c.is_control())
        .collect()
}

/// Parse metadata (name, email, phone, links, titles, skills) from resume text
pub fn parse_candidate_metadata(raw_text: &str, file_name: &str) -> ParsedResume {
    let email = extract_email(raw_text);
    let phone = extract_phone(raw_text);
    let linkedin_url = extract_linkedin(raw_text);
    let (first_name, last_name) = extract_name(raw_text, file_name);
    let (current_title, current_company) = extract_experience_headline(raw_text);
    let tags = extract_skill_tags(raw_text);

    ParsedResume {
        first_name,
        last_name,
        email,
        phone,
        linkedin_url,
        current_title,
        current_company,
        tags,
        raw_text: raw_text.to_string(),
    }
}

fn extract_email(text: &str) -> Option<String> {
    let email_re = Regex::new(r"(?i)[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}").ok()?;
    let matched = email_re.find(text)?.as_str().to_lowercase();

    // Domain typo correction matching OpenATS heuristics
    let normalized = if matched.ends_with("@gmail.coi") || matched.ends_with("@gamil.com") || matched.ends_with("@gmial.com") {
        matched.replace("@gmail.coi", "@gmail.com")
            .replace("@gamil.com", "@gmail.com")
            .replace("@gmial.com", "@gmail.com")
    } else {
        matched
    };

    Some(normalized)
}

fn extract_phone(text: &str) -> Option<String> {
    // Only inspect top 1000 characters to prevent matching date ranges or IDs
    let top_len = text.len().min(1000);
    let top_slice = &text[..top_len];

    let phone_re = Regex::new(r"(?:\+|00)?\d[\d\s().-]{7,18}\d").ok()?;
    for cap in phone_re.find_iter(top_slice) {
        let candidate = cap.as_str().trim();
        let digits: String = candidate.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 9 && digits.len() <= 15 {
            return Some(candidate.to_string());
        }
    }
    None
}

fn extract_linkedin(text: &str) -> Option<String> {
    let linkedin_re = Regex::new(r"(?i)(?:https?://)?(?:www\.)?linkedin\.com/in/([a-zA-Z0-9_-]+)").ok()?;
    let cap = linkedin_re.captures(text)?;
    let id = cap.get(1)?.as_str();
    Some(format!("https://linkedin.com/in/{}", id))
}

fn extract_name(text: &str, file_name: &str) -> (String, String) {
    // 1. Try finding a candidate name in the top 10 non-empty lines
    for line in text.lines().take(15) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.len() < 3 || trimmed.len() > 40 {
            continue;
        }

        let lower = trimmed.to_lowercase();
        if lower.contains("resume")
            || lower.contains("curriculum vitae")
            || lower.contains("page ")
            || lower.contains("@")
            || lower.contains("http")
            || lower.contains("phone")
            || lower.contains("email")
            || lower.contains("profile")
        {
            continue;
        }

        let words: Vec<&str> = trimmed.split_whitespace().collect();
        if words.len() >= 2 && words.len() <= 4 {
            // Check if words start with uppercase and look like names
            let all_names = words.iter().all(|w| {
                let first_char = w.chars().next().unwrap_or(' ');
                first_char.is_alphabetic() && first_char.is_uppercase() && !w.contains(|c: char| c.is_ascii_digit())
            });

            if all_names {
                let first = words[0].to_string();
                let last = words[1..].join(" ");
                return (first, last);
            }
        }
    }

    // 2. Fallback: Parse from filename (e.g., "Naukri_BankarSaurabh[2y_6m].pdf" or "Jane_Smith_CV.pdf")
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Candidate");

    let clean_stem = stem
        .replace("Naukri_", "")
        .replace("Resume_", "")
        .replace("_Resume", "")
        .replace("_CV", "")
        .replace("-CV", "");

    // Split on bracket if any (e.g. "[2y_6m]")
    let base = clean_stem.split('[').next().unwrap_or(&clean_stem);
    let parts: Vec<&str> = base.split(|c| c == '_' || c == '-' || c == ' ').filter(|s| !s.is_empty()).collect();

    if parts.len() >= 2 {
        (parts[0].to_string(), parts[1..].join(" "))
    } else if !parts.is_empty() {
        (parts[0].to_string(), "Candidate".to_string())
    } else {
        ("Unknown".to_string(), "Candidate".to_string())
    }
}

fn extract_experience_headline(text: &str) -> (Option<String>, Option<String>) {
    let lower = text.to_lowercase();

    let common_titles = [
        "staff backend engineer",
        "principal software engineer",
        "senior software engineer",
        "software engineer",
        "senior backend engineer",
        "backend engineer",
        "backend developer",
        "frontend engineer",
        "frontend developer",
        "full stack developer",
        "full stack engineer",
        "marketing manager",
        "assistant brand manager",
        "brand manager",
        "salesforce developer",
        "data engineer",
        "data scientist",
        "product manager",
        "devops engineer",
    ];

    let mut found_title = None;
    for title in common_titles {
        if lower.contains(title) {
            // Capitalize title
            let capitalized = title
                .split_whitespace()
                .map(|w| {
                    let mut c = w.chars();
                    match c.next() {
                        None => String::new(),
                        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    }
                })
                .collect::<Vec<String>>()
                .join(" ");
            found_title = Some(capitalized);
            break;
        }
    }

    // Simple heuristic for current company
    let mut found_company = None;
    for line in text.lines().take(30) {
        let trimmed = line.trim();
        if (trimmed.starts_with("Company:") || trimmed.starts_with("Current Company:")) && trimmed.len() > 9 {
            let comp = trimmed.split(':').nth(1).unwrap_or("").trim();
            if !comp.is_empty() {
                found_company = Some(comp.to_string());
                break;
            }
        }
    }

    (found_title, found_company)
}

fn extract_skill_tags(text: &str) -> Vec<String> {
    let skill_keywords = [
        "Rust", "Python", "Go", "Golang", "Java", "C++", "JavaScript", "TypeScript",
        "React", "Node.js", "Docker", "Kubernetes", "AWS", "PostgreSQL", "SQLite",
        "Redis", "Kafka", "GraphQL", "REST API", "FMCG", "Brand Strategy", "Salesforce",
        "Apex", "LWC", "Lightning", "Digital Marketing", "SEO", "Trade Marketing",
    ];

    let mut detected = Vec::new();
    let lower_text = text.to_lowercase();

    for skill in skill_keywords {
        let skill_lower = skill.to_lowercase();
        // Check for boundary match to avoid substring false positives
        let pattern = format!(r"(?i)\b{}\b", regex::escape(&skill_lower));
        if let Ok(re) = Regex::new(&pattern) {
            if re.is_match(&lower_text) {
                detected.push(skill.to_string());
            }
        }
    }

    detected
}

/// Directory where resumes are stored locally on the user's filesystem
pub fn get_resume_storage_dir() -> Result<PathBuf> {
    let mut dir = dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| PathBuf::from("./data"));
    dir.push("LocalATS");
    dir.push("resumes");
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create resume storage directory at {:?}", dir))?;
    Ok(dir)
}

/// Ingest a resume PDF: extracts text, parses metadata, copies file to persistent storage,
/// creates or updates candidate profile, and inserts candidate resume record.
pub fn ingest_resume_file(db: &Database, file_path: &Path) -> Result<(CandidateProfile, CandidateResume)> {
    let original_name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("resume.pdf");

    let file_size = fs::metadata(file_path).map(|m| m.len() as i64).ok();

    // 1. Extract text from PDF
    let raw_text = extract_text_from_pdf(file_path)?;

    // 2. Parse candidate metadata
    let parsed = parse_candidate_metadata(&raw_text, original_name);

    // 3. Save copy to persistent resume directory
    let storage_dir = get_resume_storage_dir()?;
    let unique_filename = format!("{}_{}", Uuid::new_v4(), original_name);
    let target_path = storage_dir.join(&unique_filename);
    fs::copy(file_path, &target_path)
        .with_context(|| format!("Failed to copy resume to {:?}", target_path))?;

    // 4. Create or find Candidate Profile
    let profile = if let Some(ref email) = parsed.email {
        if let Some(existing) = db.get_candidate_by_email(email)? {
            existing
        } else {
            create_profile_from_parsed(db, &parsed)?
        }
    } else {
        create_profile_from_parsed(db, &parsed)?
    };

    // 5. Insert Candidate Resume Record
    let resume = db.add_resume(
        profile.id,
        original_name,
        target_path.to_str().unwrap_or(""),
        file_size,
        Some(&raw_text),
    )?;

    Ok((profile, resume))
}

fn create_profile_from_parsed(db: &Database, parsed: &ParsedResume) -> Result<CandidateProfile> {
    let tags_str = if parsed.tags.is_empty() {
        None
    } else {
        Some(parsed.tags.join(", "))
    };

    let new_profile = NewCandidateProfile {
        first_name: parsed.first_name.clone(),
        last_name: parsed.last_name.clone(),
        email: parsed.email.clone(),
        phone: parsed.phone.clone(),
        linkedin_url: parsed.linkedin_url.clone(),
        current_company: parsed.current_company.clone(),
        current_title: parsed.current_title.clone(),
        source: Some("resume_ingestion".to_string()),
        tags: tags_str,
        notes: Some(format!("Auto-ingested from resume ({} characters extracted).", parsed.raw_text.len())),
    };

    db.create_candidate_profile(&new_profile)
}

/// Launch the external system PDF viewer (Chrome, Edge, Preview, Evince, etc.)
pub fn open_resume_in_external_viewer(resume_path: &Path) -> Result<()> {
    if !resume_path.exists() {
        anyhow::bail!("Resume file does not exist at {:?}", resume_path);
    }
    open::that(resume_path)
        .with_context(|| format!("Failed to launch external viewer for {:?}", resume_path))?;
    Ok(())
}
