/// Normalized resume section categories produced by [`segment_resume`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionKind {
    Header,
    Summary,
    Experience,
    Education,
    Skills,
    Projects,
    Certifications,
    Languages,
    Personal,
    Other,
}

/// Resume text segmented into logical sections while preserving line order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResumeSections {
    /// Lines appearing before the first recognized section heading.
    pub header: Vec<String>,
    pub summary: Vec<String>,
    pub experience: Vec<String>,
    pub education: Vec<String>,
    pub skills: Vec<String>,
    pub projects: Vec<String>,
    pub certifications: Vec<String>,
    pub languages: Vec<String>,
    pub personal: Vec<String>,
    pub other: Vec<String>,
}

impl ResumeSections {
    fn push_line(&mut self, kind: SectionKind, line: String) {
        match kind {
            SectionKind::Header => self.header.push(line),
            SectionKind::Summary => self.summary.push(line),
            SectionKind::Experience => self.experience.push(line),
            SectionKind::Education => self.education.push(line),
            SectionKind::Skills => self.skills.push(line),
            SectionKind::Projects => self.projects.push(line),
            SectionKind::Certifications => self.certifications.push(line),
            SectionKind::Languages => self.languages.push(line),
            SectionKind::Personal => self.personal.push(line),
            SectionKind::Other => self.other.push(line),
        }
    }
}

/// Segment raw resume text into logical sections.
pub fn segment_resume(text: &str) -> ResumeSections {
    let mut sections = ResumeSections::default();
    let mut current = SectionKind::Header;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Handle inline headers like "Key Skills: Rust, Python, Go"
        if let Some((head, rest)) = trimmed.split_once(':') {
            if let Some(kind) = classify_heading(head) {
                let rest_trimmed = rest.trim();
                if !rest_trimmed.is_empty() {
                    sections.push_line(kind, rest_trimmed.to_string());
                } else {
                    current = kind;
                }
                continue;
            }
        }

        // Handle standalone section headings
        if let Some(kind) = classify_heading(trimmed) {
            current = kind;
            continue;
        }

        sections.push_line(current, trimmed.to_string());
    }

    sections
}

fn normalize_heading(raw: &str) -> String {
    let stripped = raw.trim().trim_start_matches(|c: char| {
        matches!(
            c,
            '#' | '•'
                | '·'
                | '\u{f0b7}'
                | '▪'
                | '▸'
                | '►'
                | '➢'
                | '●'
                | '○'
                | '❖'
                | '➤'
                | '-'
                | '*'
                | '—'
                | '|'
        )
    });
    let trimmed = stripped.trim().trim_end_matches([':', '-', '—']);
    trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn classify_heading(raw: &str) -> Option<SectionKind> {
    let norm = normalize_heading(raw);
    if norm.is_empty() || norm.len() > 55 || norm.split_whitespace().count() > 6 {
        return None;
    }

    match norm.as_str() {
        "summary"
        | "professional summary"
        | "executive summary"
        | "career summary"
        | "profile summary"
        | "profile"
        | "objective"
        | "career objective"
        | "about me"
        | "about" => Some(SectionKind::Summary),

        "experience"
        | "work experience"
        | "workexperience"
        | "working experience"
        | "professional experience"
        | "work history"
        | "employment"
        | "employment history"
        | "career history"
        | "relevant experience" => Some(SectionKind::Experience),

        "education"
        | "educational qualification"
        | "educational qualifications"
        | "academic qualification"
        | "academic qualifications"
        | "academic details"
        | "academic background"
        | "education & qualifications"
        | "qualifications" => Some(SectionKind::Education),

        "skills"
        | "key skills"
        | "technical skills"
        | "technical proficiency"
        | "technical proficiencies"
        | "core competencies"
        | "competencies"
        | "areas of expertise"
        | "expertise"
        | "skills & expertise" => Some(SectionKind::Skills),

        "projects" | "key projects" | "academic projects" | "personal projects" => {
            Some(SectionKind::Projects)
        }

        "certifications"
        | "certificates"
        | "licenses & certifications"
        | "certifications & licenses"
        | "courses & certifications"
        | "training & certifications" => Some(SectionKind::Certifications),

        "languages" | "linguistic abilities" | "languages known" => Some(SectionKind::Languages),

        "personal details"
        | "personal information"
        | "personal profile"
        | "personal vitae"
        | "declaration"
        | "hobbies"
        | "interests"
        | "hobbies & interests"
        | "extra-curricular activities"
        | "extracurricular activities"
        | "references" => Some(SectionKind::Personal),

        "achievements" | "awards" | "honors & awards" | "publications" => Some(SectionKind::Other),

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_standard_resume_sections() {
        let text = "\
Jane Doe
jane@example.com | +91 9876543210

Professional Summary:
Senior Rust & TypeScript engineer.

Work Experience
Senior Engineer at Acme Corp (2021 - Present)

Backend Engineer at Beta Labs (2018 - 2021)

Education
B.Tech in Computer Science, Anna University

Key Skills: Rust, TypeScript, SQLite

Certifications
AWS Solutions Architect

Languages
English, Tamil

Declaration
I hereby declare the above is true.
";

        let s = segment_resume(text);
        assert_eq!(
            s.header,
            vec!["Jane Doe", "jane@example.com | +91 9876543210"]
        );
        assert_eq!(s.summary, vec!["Senior Rust & TypeScript engineer."]);
        assert_eq!(
            s.experience,
            vec![
                "Senior Engineer at Acme Corp (2021 - Present)",
                "Backend Engineer at Beta Labs (2018 - 2021)",
            ]
        );
        assert_eq!(
            s.education,
            vec!["B.Tech in Computer Science, Anna University"]
        );
        assert_eq!(s.skills, vec!["Rust, TypeScript, SQLite"]);
        assert_eq!(s.certifications, vec!["AWS Solutions Architect"]);
        assert_eq!(s.languages, vec!["English, Tamil"]);
        assert_eq!(s.personal, vec!["I hereby declare the above is true."]);
    }

    #[test]
    fn inline_header_does_not_steal_subsequent_lines() {
        let text = "\
Key Skills: Rust, Go
Jane Doe
jane@example.com
";
        let s = segment_resume(text);
        assert_eq!(s.skills, vec!["Rust, Go"]);
        assert_eq!(s.header, vec!["Jane Doe", "jane@example.com"]);
    }

    #[test]
    fn recognizes_markdown_headings() {
        let text = "\
# Technical Skills
Rust, SQLite, TypeScript

## Work Experience
Senior Engineer at Acme Corp
";
        let s = segment_resume(text);
        assert_eq!(s.skills, vec!["Rust, SQLite, TypeScript"]);
        assert_eq!(s.experience, vec!["Senior Engineer at Acme Corp"]);
    }
}
