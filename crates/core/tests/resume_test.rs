use std::path::Path;
use localats_core::db::Database;
use localats_core::models::NewCandidateProfile;
use localats_core::services::resume::{
    extract_text_from_file, extract_text_from_pdf, ingest_resume_file, normalize_for_search,
    parse_candidate_metadata, preview_resume_files,
};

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

#[test]
fn test_search_token_normalization_and_fts() {
    assert_eq!(normalize_for_search("C++ and C# and F#"), "cplusplus and csharp and fsharp");
    assert_eq!(normalize_for_search("ASP.NET and .NET Core, john@mail.net"), "ASP dotnet and dotnet Core, john@mail.net");
    assert_eq!(normalize_for_search("Built with Node.js and React.js"), "Built with Node Nodejs and React Reactjs");

    let db = Database::open_in_memory().expect("in-memory db");
    let c1 = db
        .create_candidate_profile(&NewCandidateProfile {
            first_name: "Alice".to_string(),
            last_name: "Dev".to_string(),
            email: Some("alice@example.com".to_string()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Senior .NET Engineer".to_string()),
            source: Some("direct".to_string()),
            tags: Some("C++, Node.js".to_string()),
            notes: None,
        })
        .unwrap();

    let c2 = db
        .create_candidate_profile(&NewCandidateProfile {
            first_name: "Bob".to_string(),
            last_name: "Marketer".to_string(),
            email: Some("bob@example.com".to_string()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Campaign Manager".to_string()),
            source: Some("direct".to_string()),
            tags: Some("Communication, SEO".to_string()),
            notes: None,
        })
        .unwrap();

    // Searching "C++" must match Alice only, NOT Bob ("Communication")
    let cpp_hits = db.search_candidates_fts("C++", 10).unwrap();
    assert_eq!(cpp_hits.len(), 1);
    assert_eq!(cpp_hits[0].id, c1.id);

    let net_hits = db.search_candidates_fts(".NET", 10).unwrap();
    assert_eq!(net_hits.len(), 1);
    assert_eq!(net_hits[0].id, c1.id);

    let node_hits = db.search_candidates_fts("Node.js", 10).unwrap();
    assert_eq!(node_hits.len(), 1);
    assert_eq!(node_hits[0].id, c1.id);

    let _ = c2;
}

#[test]
fn test_real_docx_doc_and_zip_extraction() {
    let docx_path = Path::new("/home/manu/Projects/ats-ai/testdata/Jayabharathi.docx");
    if docx_path.exists() {
        let text = extract_text_from_file(docx_path).expect("DOCX extraction should succeed");
        assert!(text.trim().len() > 50, "DOCX text should not be empty");
    }

    let doc_path = Path::new("/home/manu/Projects/ats-ai/testdata/Naukri_BalaKumar[5y_0m].doc");
    if doc_path.exists() {
        let text = extract_text_from_file(doc_path).expect("OLE2 DOC extraction should succeed");
        assert!(text.trim().len() > 50, "DOC text should not be empty");
    }

    let zip_path = Path::new("/home/manu/Projects/OpenATS/resumes_batch_48.zip");
    if zip_path.exists() {
        let db = Database::open_in_memory().expect("in-memory db");
        let preview = preview_resume_files(&db, &[zip_path.to_string_lossy().to_string()]);
        assert!(!preview.items.is_empty(), "ZIP preview should extract resume entries");
    }
}

#[test]
fn test_parser_rejects_headings_and_newline_spanning_phones() {
    // 1. Heading lines and Naukri "Not Mentioned" must not be parsed as candidate names
    let naukri_text = "\
Current Designation: Not Mentioned
Current Company: Not Mentioned
Current Location: Rajkot
Key Skills: good with team and go to market
hardiksh12@gmail.com
9033042842
Work Experience
HDFC Securities | Jan 2019 To Sep 2019
";
    let parsed = parse_candidate_metadata(naukri_text, "Hardik Sheth.pdf");
    assert_eq!(parsed.first_name, "Hardik");
    assert_eq!(parsed.last_name, "Sheth");
    assert_eq!(parsed.phone.as_deref(), Some("9033042842"));
    assert!(!parsed.tags.contains(&"Go".to_string()));

    // 2. Phone regex must NOT cross newlines across PIN code + phone or graduation years
    let pin_then_phone = "\
Ajay Bhatiya
A 407, Rang Sky city
Bharuch, Gujarat India 392011
7096675217
ajay_tn16@yahoo.com
2022
2017
2015
";
    let parsed2 = parse_candidate_metadata(pin_then_phone, "Ajay Bhatia.pdf");
    assert_eq!(parsed2.first_name, "Ajay");
    assert_eq!(parsed2.last_name, "Bhatiya");
    assert_eq!(parsed2.phone.as_deref(), Some("7096675217"));

    // 3. Real testdata files if present
    let jay_docx = Path::new("/home/manu/Projects/LocalATS/testdata/Jayabharathi.docx");
    if jay_docx.exists() {
        let txt = extract_text_from_file(jay_docx).unwrap();
        let p = parse_candidate_metadata(&txt, "Jayabharathi.docx");
        assert_ne!(p.first_name, "Professional");
        assert!(p.first_name.to_lowercase().contains("jayabharathi"));
    }

    let bala_doc = Path::new("/home/manu/Projects/LocalATS/testdata/Naukri_BalaKumar[5y_0m].doc");
    if bala_doc.exists() {
        let txt = extract_text_from_file(bala_doc).unwrap();
        let p = parse_candidate_metadata(&txt, "Naukri_BalaKumar[5y_0m].doc");
        assert_ne!(p.first_name, "WORKING");
        assert!(p.first_name.to_lowercase().contains("bala"));
    }
}
