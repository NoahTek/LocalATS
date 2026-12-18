use super::ParsedResume;

mod contact;
mod headline;
mod name;

pub(super) use headline::{
    clean_headline_field, looks_like_company, looks_like_title, split_title_at_company,
    strip_trailing_date_range,
};

/// Parse metadata (name, email, phone, links, titles, skills) from resume text
pub fn parse_candidate_metadata(raw_text: &str, file_name: &str) -> ParsedResume {
    parse_candidate_metadata_with_aliases(raw_text, file_name, &[])
}

/// Parse metadata from resume text using both the bundled skill taxonomy and
/// custom recruiter-defined aliases.
pub fn parse_candidate_metadata_with_aliases(
    raw_text: &str,
    file_name: &str,
    custom_aliases: &[crate::services::skills::CustomSkillAlias],
) -> ParsedResume {
    let plain = crate::services::resume::strip_markdown(raw_text);
    let sections = super::segment_resume(&plain);
    let email = contact::extract_email(&plain);
    let phone = contact::extract_phone(raw_text);
    let linkedin_url = contact::extract_linkedin(raw_text);
    let (first_name, last_name) = name::extract_name(&plain, file_name);
    let (mut current_title, mut current_company) =
        headline::extract_experience_headline(&plain, &sections);
    let location = super::LocationDatabase::global().find_location(
        &plain,
        &sections,
        &first_name,
        &last_name,
    );
    let educations =
        super::EducationDatabase::global().extract_educations(&plain, &sections);
    let (experiences, total_experience_years) =
        super::extract_experience_timeline(&plain, file_name, &sections);
    if let Some(first_exp) = experiences.first() {
        if current_title.is_none() {
            current_title = first_exp.title.clone();
        }
        if current_company.is_none() {
            current_company = first_exp.company.clone();
        }
    }
    let additional_links = super::extract_links(&plain, &sections);
    let certifications = super::extract_certifications(&plain, &sections, custom_aliases);
    let languages = super::extract_languages(&plain, &sections);
    let tags = crate::services::skills::SkillTaxonomy::global()
        .extract_skills_with_aliases(&plain, custom_aliases);

    let mut parsed = ParsedResume {
        first_name,
        last_name,
        email,
        phone,
        linkedin_url,
        current_title,
        current_company,
        location,
        educations,
        experiences,
        total_experience_years,
        additional_links,
        certifications,
        languages,
        audit_flags: Vec::new(),
        tags,
        raw_text: raw_text.to_string(),
    };
    parsed.audit_flags = super::audit_parsed_resume(&parsed);
    parsed
}

pub(super) fn starts_with_ascii_ci(haystack: &str, prefix: &str) -> bool {
    haystack
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

pub(super) fn strip_prefix_ascii_ci<'a>(haystack: &'a str, prefix: &str) -> Option<&'a str> {
    if starts_with_ascii_ci(haystack, prefix) {
        haystack.get(prefix.len()..)
    } else {
        None
    }
}

pub(super) fn find_ascii_ci(haystack: &str, needle_lower: &str) -> Option<usize> {
    let n_bytes = needle_lower.as_bytes();
    if n_bytes.is_empty() || haystack.len() < n_bytes.len() {
        return None;
    }
    haystack.char_indices().find_map(|(idx, _)| {
        let rest = &haystack.as_bytes()[idx..];
        if rest.len() >= n_bytes.len() && rest[..n_bytes.len()].eq_ignore_ascii_case(n_bytes) {
            Some(idx)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_phone_does_not_swallow_after_pin_code() {
        let text = "Address: Ahmedabad 392011 7096675217\nEmail: test@example.com";
        assert_eq!(contact::extract_phone(text).as_deref(), Some("7096675217"));
    }

    #[test]
    fn extract_phone_handles_standard_and_spaced_formats() {
        assert_eq!(
            contact::extract_phone("Mobile: +91 98765 43210").as_deref(),
            Some("+91 98765 43210")
        );
        assert_eq!(
            contact::extract_phone("Phone: 8 8 8 8 5 8 5 6 9 5").as_deref(),
            Some("8888585695")
        );
        assert_eq!(contact::extract_phone("Tenure: 2015-2019"), None);
    }

    #[test]
    fn clean_headline_field_strips_stray_markdown_markers() {
        assert_eq!(
            clean_headline_field("Executive-Equity advisor.*"),
            "Executive-Equity advisor."
        );
        assert_eq!(
            clean_headline_field("_**Senior `Backend` Engineer**_"),
            "Senior Backend Engineer"
        );
    }

    #[test]
    fn split_title_at_company_handles_unicode_safely() {
        assert_eq!(
            split_title_at_company("İstanbul Lead at Acme Corp"),
            Some(("İstanbul Lead".to_string(), "Acme Corp".to_string()))
        );
    }

    #[test]
    fn extract_experience_headline_handles_unicode_case_expansion_safely() {
        let text = "İstanbul Lead\nRole: İstanbul Senior Engineer\nİstanbul currently working at İstanbul Bank";
        let sections = crate::services::resume::segment_resume(text);
        let (title, company) = headline::extract_experience_headline(text, &sections);
        assert_eq!(title.as_deref(), Some("İstanbul Senior Engineer"));
        assert_eq!(company.as_deref(), Some("İstanbul Bank"));
    }

    #[test]
    fn clean_headline_field_and_name_handle_unicode_case_expansion_safely() {
        assert_eq!(
            clean_headline_field("İstanbul Tech Ltd as an İstanbul Lead"),
            "İstanbul Tech Ltd"
        );
        assert_eq!(
            clean_headline_field("Role: İstanbul Advisor (currently working here)"),
            "İstanbul Advisor"
        );
        assert_eq!(
            name::clean_candidate_name_line("İstanbul User http://example.com"),
            "stanbul User"
        );
    }
}
