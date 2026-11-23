use std::path::Path;
use localats_core::db::Database;
use localats_core::services::resume::{extract_text_from_pdf, ingest_resume_file, parse_candidate_metadata};

#[test]
fn test_resume_metadata_parser() {
    let raw_sample = r#"
John Doe
Staff Backend Engineer
john.doe@example.com | +91 98765 43210 | https://linkedin.com/in/johndoe
Company: Tech Systems Corp

Summary:
Experienced backend developer specializing in distributed systems, Rust, Go, PostgreSQL, AWS, and Docker.
    "#;

    let parsed = parse_candidate_metadata(raw_sample, "John_Doe_CV.pdf");

    assert_eq!(parsed.first_name, "John");
    assert_eq!(parsed.last_name, "Doe");
    assert_eq!(parsed.email.as_deref(), Some("john.doe@example.com"));
    assert!(parsed.phone.is_some());
    assert_eq!(parsed.linkedin_url.as_deref(), Some("https://linkedin.com/in/johndoe"));
    assert_eq!(parsed.current_title.as_deref(), Some("Staff Backend Engineer"));
    assert_eq!(parsed.current_company.as_deref(), Some("Tech Systems Corp"));
    assert!(parsed.tags.contains(&"Rust".to_string()));
    assert!(parsed.tags.contains(&"PostgreSQL".to_string()));
    assert!(parsed.tags.contains(&"AWS".to_string()));
}

#[test]
fn test_real_pdf_ingestion_and_fts_search() {
    let sample_pdf_path = Path::new("/home/manu/Projects/OpenATS/backend/storage/private/resumes/a3bfb96d-cd8e-418a-8a9e-2dc6cfcf5a61.pdf");
    if !sample_pdf_path.exists() {
        eprintln!("Sample PDF not found, skipping real PDF test.");
        return;
    }

    // 1. Verify text extraction works on real PDF
    let text = extract_text_from_pdf(sample_pdf_path).expect("PDF text extraction should succeed");
    assert!(!text.trim().is_empty(), "Extracted text should not be empty");

    // 2. Ingest into database
    let db = Database::open_in_memory().expect("In-memory DB should initialize");
    let (profile, resume) = ingest_resume_file(&db, sample_pdf_path).expect("Ingestion should succeed");

    assert!(profile.id > 0);
    assert_eq!(resume.candidate_profile_id, profile.id);
    assert!(resume.raw_text.is_some());

    // 3. Verify resumes list query
    let resumes = db.list_resumes_for_candidate(profile.id).expect("Should list resumes");
    assert_eq!(resumes.len(), 1);
    assert_eq!(resumes[0].id, resume.id);

    // 4. Verify FTS5 search finds the candidate via text inside the resume
    // Pick words that exist in the resume text
    let words: Vec<&str> = text.split_whitespace().filter(|w| w.len() > 5 && w.chars().all(|c| c.is_alphabetic())).collect();
    if let Some(&search_word) = words.get(5) {
        let fts_results = db.search_candidates_fts(search_word, 10).expect("FTS search should succeed");
        assert!(!fts_results.is_empty(), "FTS5 should match candidate from resume text word '{}'", search_word);
        assert_eq!(fts_results[0].id, profile.id);
    }
}
