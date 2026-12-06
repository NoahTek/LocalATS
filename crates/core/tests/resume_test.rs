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

#[test]
fn test_leading_initials_moved_to_last_name() {
    let cases = [
        ("M. KARTHIK\nvetrikarthik2000@yahoo.com", "M Karthik Updated CV.docx", "Karthik", "M."),
        ("CURRICULUM VITAE\nT.UMESH\nt.umesh_1990@yahoo.com", "T Umesh.pdf", "Umesh", "T."),
        ("V. K. Prasah\nprasah@example.com", "Naukri_VKPRASAH[4y_7m].pdf", "Prasah", "V. K."),
        ("V.K. Prasah\nprasah@example.com", "Prasah.pdf", "Prasah", "V.K."),
        ("E.Siva sha\nsivashamail@gmail.com", "Naukri_SIVASHAE[3y_3m].pdf", "Siva", "Sha E."),
    ];

    for (text, file_name, expected_first, expected_last) in cases {
        let parsed = parse_candidate_metadata(text, file_name);
        assert_eq!(parsed.first_name, expected_first, "file={file_name}");
        assert_eq!(parsed.last_name, expected_last, "file={file_name}");
    }

    for file_name in [
        "T Umesh.pdf",
        "M Karthik Updated CV.docx",
        "Naukri_VGIRIDHAR[4y_0m].docx",
        "Naukri_SathishKumar[1y_1m].pdf",
        "Naukri_Shenbgavalli[5y_6m].pdf",
    ] {
        let path = Path::new("/home/manu/Projects/LocalATS/testdata").join(file_name);
        if path.exists() {
            let txt = extract_text_from_file(&path).unwrap();
            let parsed = parse_candidate_metadata(&txt, file_name);
            assert!(
                parsed.first_name.trim_end_matches('.').len() > 1,
                "first_name should not be an initial for {file_name}: got '{}'",
                parsed.first_name
            );
        }
    }
}

#[test]
fn test_noisy_layout_pdf_names_from_testdata() {
    let cases = [
        ("Mani Ratnam Tyagi.pdf", "Mani", "Ratnam Tyagi"),
        ("Naukri_ChandanManojZulya[2y_8m].pdf", "Chandan", "Zulya"),
        ("Naukri_KumarPramodJagtap[4y_0m].pdf", "Kumar", "Jagtap"),
        ("Naukri_Kumaresh[1y_1m].pdf", "Kumaresh", "R"),
    ];

    for (file_name, expected_first, expected_last) in cases {
        let path = Path::new("/home/manu/Projects/LocalATS/testdata").join(file_name);
        if path.exists() {
            let txt = extract_text_from_file(&path).unwrap();
            let parsed = parse_candidate_metadata(&txt, file_name);
            assert_eq!(parsed.first_name, expected_first, "file={file_name}");
            assert_eq!(parsed.last_name, expected_last, "file={file_name}");
        }
    }
}

#[test]
fn test_text_quality_gate_and_ocr_fallback() {
    use localats_core::services::resume::{
        extract_text_from_file_with_ocr, is_text_quality_sufficient, OcrEngine,
    };

    // Too short -> fails
    assert!(!is_text_quality_sufficient("Scanned by CamScanner"));

    // Missing '@' -> fails
    let no_email = "experienced equity dealer working at sharekhan for five years managing client portfolios and derivatives trading in chennai";
    assert!(!is_text_quality_sufficient(&no_email.repeat(2)));

    // Corrupted CMap text -> fails
    let corrupted = "To work in an organizaton where I can enhance iy working skill experience and strength and help the organizaton to achieve its objectves at the saie tie Digital mquity dmalmr KOTAK SECURITIES LTD PGDFM Post graduatoo diploma io foaocial maoagmmmot chandan@giail.coi";
    assert!(!is_text_quality_sufficient(corrupted));

    // Clean resume text -> passes
    let clean = "Ankit Joshi Noida Sector 72 Phone: 9717105547 Email: ajankijoshi@gmail.com Objectives To be an asset to the organization through continuous learning and hard work in financial markets, equity research, and portfolio management";
    assert!(is_text_quality_sufficient(clean));

    // Integration: scanned & corrupted-CMap PDFs in testdata when `lit` is installed
    let mahendra = Path::new("/home/manu/Projects/LocalATS/testdata/Naukri_mahendrachauhan[5y_0m].pdf");
    if mahendra.exists() {
        let txt = extract_text_from_file_with_ocr(mahendra, OcrEngine::OcriaNano).unwrap();
        let parsed = parse_candidate_metadata(&txt, "Naukri_mahendrachauhan[5y_0m].pdf");
        assert!(parsed.email.is_some(), "expected OCR to extract email for Mahendra");
    }

    let chandan = Path::new("/home/manu/Projects/LocalATS/testdata/Naukri_ChandanManojZulya[2y_8m].pdf");
    if chandan.exists() {
        let txt = extract_text_from_file_with_ocr(chandan, OcrEngine::OcriaNano).unwrap();
        assert!(
            txt.to_lowercase().contains("organization"),
            "expected OCR to fix corrupted CMap text for Chandan"
        );
    }
}

#[test]
fn test_skill_aliases_and_retag_all_candidates() {
    use localats_core::services::skills::SkillCategory;

    let db = Database::open_in_memory().expect("in-memory db");
    let profile = db
        .create_candidate_profile(&NewCandidateProfile {
            first_name: "Asha".to_string(),
            last_name: "Verma".to_string(),
            email: Some("asha.verma@example.com".to_string()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Accountant".to_string()),
            source: Some("direct".to_string()),
            tags: Some("stale noisy tag".to_string()),
            notes: None,
        })
        .expect("create profile");

    let manual_only = db
        .create_candidate_profile(&NewCandidateProfile {
            first_name: "Ravi".to_string(),
            last_name: "Kumar".to_string(),
            email: Some("ravi.kumar@example.com".to_string()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Developer".to_string()),
            source: Some("direct".to_string()),
            tags: Some("postgres".to_string()),
            notes: None,
        })
        .expect("create manual profile");

    db.add_resume(
        profile.id,
        "asha.pdf",
        "/tmp/asha.pdf",
        Some(100),
        Some("Key Skills: Tally Prime, GST, Excel"),
    )
    .expect("save resume");

    db.upsert_skill_alias("tally prime", "TallyPrime", SkillCategory::HardSkill)
        .expect("upsert alias");
    let aliases = db.list_skill_aliases().expect("list aliases");
    assert_eq!(aliases.len(), 1);
    assert_eq!(aliases[0].canonical_name, "TallyPrime");

    let updated_count = db.retag_all_candidates().expect("retag all candidates");
    assert_eq!(updated_count, 2);

    let refreshed = db
        .get_candidate_profile(profile.id)
        .expect("get profile")
        .expect("profile exists");
    assert_eq!(refreshed.current_title.as_deref(), Some("Accountant"));
    let tags = refreshed.tags.unwrap_or_default();
    assert!(tags.contains("TallyPrime"), "tags were: {tags}");
    assert!(tags.contains("Accounting"), "tags were: {tags}");
    assert!(tags.contains("Excel"), "tags were: {tags}");
    assert!(!tags.contains("stale noisy tag"), "tags were: {tags}");

    let all_tags = db.list_tags().expect("list tags");
    assert!(all_tags.iter().any(|t| t.name == "TallyPrime" && t.candidate_count >= 1));

    // Deleting the resume should also remove its raw_text from FTS5 search
    let resumes = db
        .list_resumes_for_candidate(profile.id)
        .expect("list resumes");
    assert_eq!(resumes.len(), 1);
    let hits_before = db.search_candidates_fts("Tally", 10).expect("fts before");
    assert!(hits_before.iter().any(|c| c.id == profile.id));

    db.delete_candidate_resume(resumes[0].id)
        .expect("delete resume");
    let hits_after = db.search_candidates_fts("Tally", 10).expect("fts after");
    assert!(!hits_after.iter().any(|c| c.id == profile.id));

    let refreshed_manual = db
        .get_candidate_profile(manual_only.id)
        .expect("get manual profile")
        .expect("manual profile exists");
    assert_eq!(refreshed_manual.tags.as_deref(), Some("PostgreSQL"));

    assert!(db.delete_skill_alias("tally prime").expect("delete alias"));
    assert!(db.list_skill_aliases().expect("list aliases").is_empty());
}

#[test]
fn test_zip_entry_exceeding_max_size_is_rejected() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let db = Database::open_in_memory().expect("in-memory db");
    let tmp = tempfile::tempdir().expect("tempdir");
    let zip_path = tmp.path().join("oversized.zip");

    let file = std::fs::File::create(&zip_path).expect("create zip");
    let mut zw = zip::ZipWriter::new(file);
    zw.start_file(
        "huge_resume.doc",
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
    )
    .expect("start_file");
    // 26 MB of zeros compresses to ~26 KB on disk, exceeding the 25 MB limit
    let chunk = vec![0u8; 1024 * 1024];
    for _ in 0..26 {
        zw.write_all(&chunk).expect("write_all");
    }
    zw.finish().expect("finish zip");

    let preview = preview_resume_files(&db, &[zip_path.to_string_lossy().to_string()]);
    assert!(preview.items.is_empty());
    assert!(
        preview.errors.iter().any(|e| e.contains("exceeds 25 MB limit")),
        "expected 25 MB limit error, got: {:?}",
        preview.errors
    );
}
