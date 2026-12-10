use serde::{Deserialize, Serialize};

use super::ParsedResume;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuditSeverity {
    Warning,
    Info,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditFlag {
    pub code: String,
    pub field: String,
    pub severity: AuditSeverity,
    pub message: String,
}

/// Inspect a parsed resume and return quality/coverage flags for review UIs.
pub fn audit_parsed_resume(parsed: &ParsedResume) -> Vec<AuditFlag> {
    let mut flags = Vec::new();

    let full_name = format!("{} {}", parsed.first_name, parsed.last_name)
        .trim()
        .to_string();

    if full_name.is_empty() {
        flags.push(AuditFlag {
            code: "missing_name".to_string(),
            field: "name".to_string(),
            severity: AuditSeverity::Warning,
            message: "Candidate name could not be extracted".to_string(),
        });
    } else {
        let lower = full_name.to_lowercase();
        if lower == "unknown candidate"
            || lower == "curriculum vitae"
            || lower == "resume"
            || lower == "profile"
            || lower.starts_with("page ")
            || lower.ends_with(".pdf")
            || lower.ends_with(".docx")
            || lower.ends_with(".doc")
            || is_degree_like_name(&lower)
            || is_address_like_name(&lower)
        {
            flags.push(AuditFlag {
                code: "placeholder_name".to_string(),
                field: "name".to_string(),
                severity: AuditSeverity::Warning,
                message: "Extracted name looks like a placeholder, degree, address, or filename"
                    .to_string(),
            });
        }
    }

    match parsed.email.as_deref().map(str::trim) {
        Some(email) if !email.is_empty() && email.contains('@') => {}
        _ => {
            flags.push(AuditFlag {
                code: "missing_email".to_string(),
                field: "email".to_string(),
                severity: AuditSeverity::Warning,
                message: "Email address is missing or invalid".to_string(),
            });
        }
    }

    let phone_digits = parsed
        .phone
        .as_deref()
        .map(|p| p.chars().filter(|c| c.is_ascii_digit()).count())
        .unwrap_or(0);
    if phone_digits < 6 {
        flags.push(AuditFlag {
            code: "missing_phone".to_string(),
            field: "phone".to_string(),
            severity: AuditSeverity::Warning,
            message: "Phone number is missing or incomplete".to_string(),
        });
    }

    if parsed.location.is_none() {
        flags.push(AuditFlag {
            code: "missing_location".to_string(),
            field: "location".to_string(),
            severity: AuditSeverity::Info,
            message: "Location could not be resolved".to_string(),
        });
    }

    if parsed.educations.is_empty() {
        flags.push(AuditFlag {
            code: "missing_education".to_string(),
            field: "education".to_string(),
            severity: AuditSeverity::Info,
            message: "No formal degree or qualification detected".to_string(),
        });
    }

    flags
}

fn is_degree_like_name(lower_name: &str) -> bool {
    const DEGREE_TOKENS: &[&str] = &[
        "m.com",
        "b.com",
        "b.tech",
        "m.tech",
        "b.e",
        "m.e",
        "bba",
        "mba",
        "bca",
        "mca",
        "b.sc",
        "m.sc",
        "ph.d",
        "diploma",
        "graduate",
        "post graduate",
        "engineering",
        "computer science",
    ];
    DEGREE_TOKENS.iter().any(|tok| {
        lower_name
            .split(|c: char| !c.is_alphanumeric() && c != '.')
            .any(|w| w == *tok)
            || (tok.contains(' ') && lower_name.contains(tok))
    })
}

fn is_address_like_name(lower_name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "no ", "no.", "no-", "no:", "door no", "plot no", "flat no", "h.no", "house no", "d.no",
    ];
    if PREFIXES.iter().any(|p| lower_name.starts_with(p)) {
        return true;
    }

    const TOKENS: &[&str] = &[
        " nagar",
        " street",
        " road",
        " colony",
        " avenue",
        " layout",
        " sector",
        " cross",
        " main road",
        " lane",
        " apartment",
        " bldg",
        " floor",
    ];
    TOKENS.iter().any(|t| lower_name.contains(t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::resume::parse_candidate_metadata;

    #[test]
    fn flags_placeholder_degree_and_address_names() {
        let mut parsed = parse_candidate_metadata("hello@example.com\n9876543210", "cv.pdf");
        parsed.first_name = "B.Tech".to_string();
        parsed.last_name = "Computer Science".to_string();
        let flags = audit_parsed_resume(&parsed);
        assert!(flags.iter().any(|f| f.code == "placeholder_name"));

        parsed.first_name = "No 79,".to_string();
        parsed.last_name = "Karunanidhi Nagar".to_string();
        let flags2 = audit_parsed_resume(&parsed);
        assert!(flags2.iter().any(|f| f.code == "placeholder_name"));
    }

    #[test]
    fn clean_resume_has_no_warning_flags() {
        let text = "\
Jane Doe
Bengaluru, India
jane.doe@example.com
+91 9876543210

Education
B.Tech in Computer Science, 2020
";
        let parsed = parse_candidate_metadata(text, "Jane_Doe.pdf");
        let warnings: Vec<_> = parsed
            .audit_flags
            .iter()
            .filter(|f| f.severity == AuditSeverity::Warning)
            .collect();
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    }
}
