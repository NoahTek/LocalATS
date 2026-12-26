use localats_core::db::Database;
use localats_core::models::NewCandidateProfile;
use localats_core::services::resume::{
    extract_text_from_file, extract_text_from_pdf, ingest_resume_file, normalize_for_search,
    parse_candidate_metadata, preview_resume_files,
};
use std::path::Path;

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
    assert_eq!(
        parsed.linkedin_url.as_deref(),
        Some("https://linkedin.com/in/johndoe")
    );
    assert_eq!(
        parsed.current_title.as_deref(),
        Some("Staff Backend Engineer")
    );
    assert_eq!(parsed.current_company.as_deref(), Some("Tech Systems Corp"));
    assert!(parsed.tags.contains(&"Rust".to_string()));
    assert!(parsed.tags.contains(&"PostgreSQL".to_string()));
    assert!(parsed.tags.contains(&"AWS".to_string()));
}

#[test]
fn test_real_pdf_ingestion_and_fts_search() {
    let sample_pdf_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/T Umesh.pdf");
    if !sample_pdf_path.exists() {
        eprintln!("Sample PDF not found, skipping real PDF test.");
        return;
    }

    // 1. Verify text extraction works on real PDF
    let text = extract_text_from_pdf(&sample_pdf_path).expect("PDF text extraction should succeed");
    assert!(
        !text.trim().is_empty(),
        "Extracted text should not be empty"
    );

    // 2. Ingest into database
    let db = Database::open_in_memory().expect("In-memory DB should initialize");
    let (profile, resume) =
        ingest_resume_file(&db, &sample_pdf_path).expect("Ingestion should succeed");

    assert!(uuid::Uuid::parse_str(&profile.id).is_ok());
    assert_eq!(resume.candidate_profile_id, profile.id);
    assert!(resume.raw_text.is_some());

    // 3. Verify resumes list query
    let resumes = db
        .list_resumes_for_candidate(&profile.id)
        .expect("Should list resumes");
    assert_eq!(resumes.len(), 1);
    assert_eq!(resumes[0].id, resume.id);

    // 4. Verify FTS5 search finds the candidate via text inside the resume
    // Pick words that exist in the resume text
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| w.len() > 5 && w.chars().all(|c| c.is_alphabetic()))
        .collect();
    if let Some(&search_word) = words.get(5) {
        let fts_results = db
            .search_candidates_fts(search_word, 10)
            .expect("FTS search should succeed");
        assert!(
            !fts_results.is_empty(),
            "FTS5 should match candidate from resume text word '{}'",
            search_word
        );
        assert_eq!(fts_results[0].id, profile.id);
    }
}

#[test]
fn test_search_token_normalization_and_fts() {
    assert_eq!(
        normalize_for_search("C++ and C# and F#"),
        "cplusplus and csharp and fsharp"
    );
    assert_eq!(
        normalize_for_search("ASP.NET and .NET Core, john@mail.net"),
        "ASP dotnet and dotnet Core, john@mail.net"
    );
    assert_eq!(
        normalize_for_search("Built with Node.js and React.js"),
        "Built with Node Nodejs and React Reactjs"
    );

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
            ..Default::default()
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
            ..Default::default()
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
    let docx_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/Jayabharathi.docx");
    if docx_path.exists() {
        let text = extract_text_from_file(&docx_path).expect("DOCX extraction should succeed");
        assert!(text.trim().len() > 50, "DOCX text should not be empty");
    }

    let doc_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/Naukri_BalaKumar[5y_0m].doc");
    if doc_path.exists() {
        let text = extract_text_from_file(&doc_path).expect("OLE2 DOC extraction should succeed");
        assert!(text.trim().len() > 50, "DOC text should not be empty");
    }

    let temp_zip = std::env::temp_dir().join(format!("localats_test_{}.zip", uuid::Uuid::new_v4()));
    {
        let file = std::fs::File::create(&temp_zip).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("sample_resume.rtf", options).unwrap();
        use std::io::Write;
        zip.write_all(
            br"{\rtf1\ansi Jane Doe \par jane.doe@example.com \par Senior Rust Engineer}",
        )
        .unwrap();
        zip.finish().unwrap();
    }
    {
        let db = Database::open_in_memory().expect("in-memory db");
        let preview = preview_resume_files(&db, &[temp_zip.to_string_lossy().to_string()]);
        assert!(
            !preview.items.is_empty(),
            "ZIP preview should extract resume entries"
        );
    }
    let _ = std::fs::remove_file(&temp_zip);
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
    let jay_docx = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/Jayabharathi.docx");
    if jay_docx.exists() {
        let txt = extract_text_from_file(&jay_docx).unwrap();
        let p = parse_candidate_metadata(&txt, "Jayabharathi.docx");
        assert_ne!(p.first_name, "Professional");
        assert!(p.first_name.to_lowercase().contains("jayabharathi"));
    }

    let bala_doc =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/Naukri_BalaKumar[5y_0m].doc");
    if bala_doc.exists() {
        let txt = extract_text_from_file(&bala_doc).unwrap();
        let p = parse_candidate_metadata(&txt, "Naukri_BalaKumar[5y_0m].doc");
        assert_ne!(p.first_name, "WORKING");
        assert!(p.first_name.to_lowercase().contains("bala"));
    }
}

#[test]
fn test_leading_initials_moved_to_last_name() {
    let cases = [
        (
            "M. KARTHIK\nvetrikarthik2000@yahoo.com",
            "M Karthik Updated CV.docx",
            "Karthik",
            "M.",
        ),
        (
            "CURRICULUM VITAE\nT.UMESH\nt.umesh_1990@yahoo.com",
            "T Umesh.pdf",
            "Umesh",
            "T.",
        ),
        (
            "V. K. Prasah\nprasah@example.com",
            "Naukri_VKPRASAH[4y_7m].pdf",
            "Prasah",
            "V. K.",
        ),
        (
            "V.K. Prasah\nprasah@example.com",
            "Prasah.pdf",
            "Prasah",
            "V.K.",
        ),
        (
            "E.Siva sha\nsivashamail@gmail.com",
            "Naukri_SIVASHAE[3y_3m].pdf",
            "Siva",
            "Sha E.",
        ),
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
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata")
            .join(file_name);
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
        (
            "Naukri_ChandanManojZulya[2y_8m].pdf",
            "Chandan",
            "Manoj Zulya",
        ),
        ("Naukri_KumarPramodJagtap[4y_0m].pdf", "Kumar", "Jagtap"),
        ("Naukri_Kumaresh[1y_1m].pdf", "Kumaresh", "R"),
    ];

    for (file_name, expected_first, expected_last) in cases {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata")
            .join(file_name);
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
    let mahendra = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/Naukri_mahendrachauhan[5y_0m].pdf");
    if mahendra.exists() {
        let txt = extract_text_from_file_with_ocr(&mahendra, OcrEngine::OcriaNano).unwrap();
        let parsed = parse_candidate_metadata(&txt, "Naukri_mahendrachauhan[5y_0m].pdf");
        assert!(
            parsed.email.is_some(),
            "expected OCR to extract email for Mahendra"
        );
    }

    let chandan = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/Naukri_ChandanManojZulya[2y_8m].pdf");
    if chandan.exists() {
        let txt = extract_text_from_file_with_ocr(&chandan, OcrEngine::OcriaNano).unwrap();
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
            ..Default::default()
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
            ..Default::default()
        })
        .expect("create manual profile");

    db.add_resume(
        &profile.id,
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
        .get_candidate_profile(&profile.id)
        .expect("get profile")
        .expect("profile exists");
    assert_eq!(refreshed.current_title.as_deref(), Some("Accountant"));
    let tags = refreshed.tags.unwrap_or_default();
    assert!(tags.contains("TallyPrime"), "tags were: {tags}");
    assert!(tags.contains("Accounting"), "tags were: {tags}");
    assert!(tags.contains("Excel"), "tags were: {tags}");
    assert!(!tags.contains("stale noisy tag"), "tags were: {tags}");

    let all_tags = db.list_tags().expect("list tags");
    assert!(all_tags
        .iter()
        .any(|t| t.name == "TallyPrime" && t.candidate_count >= 1));

    // Deleting the resume should also remove its raw_text from FTS5 search
    let resumes = db
        .list_resumes_for_candidate(&profile.id)
        .expect("list resumes");
    assert_eq!(resumes.len(), 1);
    let hits_before = db.search_candidates_fts("Tally", 10).expect("fts before");
    assert!(hits_before.iter().any(|c| c.id == profile.id));

    db.delete_candidate_resume(&resumes[0].id)
        .expect("delete resume");
    let hits_after = db.search_candidates_fts("Tally", 10).expect("fts after");
    assert!(!hits_after.iter().any(|c| c.id == profile.id));

    let refreshed_manual = db
        .get_candidate_profile(&manual_only.id)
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
        preview
            .errors
            .iter()
            .any(|e| e.contains("exceeds 25 MB limit")),
        "expected 25 MB limit error, got: {:?}",
        preview.errors
    );
}

#[test]
#[ignore]
fn test_testdata_audit_report() {
    use localats_core::services::resume::AuditSeverity;
    use std::path::PathBuf;

    let db = Database::open_in_memory().expect("in-memory db");
    let testdata_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("testdata");

    let mut files: Vec<String> = std::fs::read_dir(&testdata_dir)
        .expect("read testdata dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    files.sort();

    let preview = preview_resume_files(&db, &files);
    let total = preview.items.len();

    let mut has_name = 0usize;
    let mut has_email = 0usize;
    let mut has_phone = 0usize;
    let mut has_loc = 0usize;
    let mut has_edu = 0usize;
    let mut has_exp_yrs = 0usize;
    let mut has_skills = 0usize;
    let mut warn_count = 0usize;
    let mut total_score = 0u64;

    println!("\n=== TESTDATA PARSE REPORT ({total} files) ===");
    for item in &preview.items {
        let name = format!("{} {}", item.first_name, item.last_name)
            .trim()
            .to_string();
        let name_ok = !name.is_empty()
            && !item
                .audit_flags
                .iter()
                .any(|f| f.code == "placeholder_name" || f.code == "missing_name");
        let email_ok = item.email.is_some();
        let phone_ok = item.phone.is_some();
        let loc_ok = item.location.is_some();
        let edu_ok = !item.educations.is_empty();
        let exp_ok = item.total_experience_years.is_some();
        let skills_ok = !item.tags.trim().is_empty();

        if name_ok {
            has_name += 1;
        }
        if email_ok {
            has_email += 1;
        }
        if phone_ok {
            has_phone += 1;
        }
        if loc_ok {
            has_loc += 1;
        }
        if edu_ok {
            has_edu += 1;
        }
        if exp_ok {
            has_exp_yrs += 1;
        }
        if skills_ok {
            has_skills += 1;
        }

        let warns: Vec<&str> = item
            .audit_flags
            .iter()
            .filter(|f| f.severity == AuditSeverity::Warning)
            .map(|f| f.code.as_str())
            .collect();
        if !warns.is_empty() {
            warn_count += 1;
        }

        // Weighted 100-pt completeness score:
        // Name(15) + Email(20) + Phone(15) + Location(15) + Education(15) + ExpYears(10) + Skills(10)
        let score = (if name_ok { 15 } else { 0 })
            + (if email_ok { 20 } else { 0 })
            + (if phone_ok { 15 } else { 0 })
            + (if loc_ok { 15 } else { 0 })
            + (if edu_ok { 15 } else { 0 })
            + (if exp_ok { 10 } else { 0 })
            + (if skills_ok { 10 } else { 0 });
        total_score += score as u64;

        println!(
            "[{score:3}/100] {:36} | {:7} | {} | loc={:?} | edu={:?} | exp={:?} | warns={:?}",
            item.file_name,
            item.parse_method,
            name,
            item.location.as_deref().unwrap_or("-"),
            item.highest_education.as_deref().unwrap_or("-"),
            item.total_experience_years,
            warns,
        );
    }

    let avg_score = if total > 0 {
        total_score as f64 / total as f64
    } else {
        0.0
    };
    println!(
        "\n=== SUMMARY ({total} files, {} errors) ===",
        preview.errors.len()
    );
    println!("Average Score : {avg_score:.1} / 100");
    println!("Name (clean)  : {has_name}/{total}");
    println!("Email         : {has_email}/{total}");
    println!("Phone         : {has_phone}/{total}");
    println!("Location      : {has_loc}/{total}");
    println!("Education     : {has_edu}/{total}");
    println!("Exp Years     : {has_exp_yrs}/{total}");
    println!("Skills/Tags   : {has_skills}/{total}");
    println!("With Warnings : {warn_count}/{total}");
}

#[test]
#[ignore]
fn test_commit_testdata_to_default_db() {
    use localats_core::services::resume::{commit_reviewed_resumes, CommitResumeItem};
    use std::path::PathBuf;

    let db = Database::open_default().expect("open default db");
    let testdata_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("testdata");

    let mut files: Vec<String> = std::fs::read_dir(&testdata_dir)
        .expect("read testdata dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    files.sort();

    let preview = preview_resume_files(&db, &files);
    let commit_items: Vec<CommitResumeItem> = preview
        .items
        .into_iter()
        .filter(|i| i.status != "error")
        .map(|i| CommitResumeItem {
            staged_path: i.staged_path,
            file_name: i.file_name,
            first_name: if i.first_name.trim().is_empty() {
                "Candidate".to_string()
            } else {
                i.first_name
            },
            last_name: i.last_name,
            email: i.email,
            phone: i.phone,
            linkedin_url: i.linkedin_url,
            current_title: i.current_title,
            current_company: i.current_company,
            location: i.location,
            highest_education: i.highest_education,
            educations: i.educations,
            experiences: i.experiences,
            total_experience_years: i.total_experience_years,
            additional_links: i.additional_links,
            certifications: i.certifications,
            languages: i.languages,
            tags: if i.tags.trim().is_empty() {
                None
            } else {
                Some(i.tags)
            },
            update_if_duplicate: true,
            raw_text: Some(i.raw_text),
            parse_method: Some(i.parse_method),
        })
        .collect();

    let res = commit_reviewed_resumes(&db, &commit_items, None, None);
    println!(
        "\n=== COMMITTED TO DEFAULT DB ===\nsubmitted={}, created={}, updated={}, skipped={}, errors={:?}",
        res.submitted, res.created, res.updated, res.skipped, res.errors
    );
}

#[test]
#[ignore]
fn test_ocr_engine_comparison() {
    use localats_core::services::resume::{
        extract_texts_batch_with_method, AuditSeverity, OcrEngine,
    };
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    let testdata_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("testdata");

    let targets = [
        "Naukri_ChandanManojZulya[2y_8m].pdf",
        "Naukri_mahendrachauhan[5y_0m].pdf",
        "Shweta Dubey.pdf",
        "kkodedara143@gmailDotcom.pdf",
    ];
    let paths: Vec<PathBuf> = targets.iter().map(|f| testdata_dir.join(f)).collect();
    let path_refs: Vec<&Path> = paths.iter().map(|p| p.as_path()).collect();

    println!("\n=== BATCHED OCR ENGINE COMPARISON (OcriaNano vs IndraOcr vs Tesseract) ===");
    for (label, engine) in [
        ("ocria-nano", OcrEngine::OcriaNano),
        ("indra-ocr ", OcrEngine::IndraOcr),
        ("tesseract ", OcrEngine::Tesseract),
    ] {
        let t0 = Instant::now();
        let results = extract_texts_batch_with_method(&path_refs, engine);
        let batch_elapsed = t0.elapsed().as_secs_f32();
        let mut total_score: u32 = 0;

        println!(
            "\n--- {label} (batch total: {batch_elapsed:.2}s for {} files) ---",
            targets.len()
        );
        for (file_name, res) in targets.iter().zip(results) {
            match res {
                Ok((raw_text, method)) => {
                    let parsed = parse_candidate_metadata(&raw_text, file_name);
                    let name = format!("{} {}", parsed.first_name, parsed.last_name)
                        .trim()
                        .to_string();
                    let name_ok = !name.is_empty()
                        && !parsed
                            .audit_flags
                            .iter()
                            .any(|f| f.code == "placeholder_name" || f.code == "missing_name");
                    let email_ok = parsed.email.is_some();
                    let phone_ok = parsed.phone.is_some();
                    let loc_ok = parsed.location.is_some();
                    let edu_ok = !parsed.educations.is_empty();
                    let exp_ok = parsed.total_experience_years.is_some();
                    let skills_ok = !parsed.tags.is_empty();

                    let score = (if name_ok { 15 } else { 0 })
                        + (if email_ok { 20 } else { 0 })
                        + (if phone_ok { 15 } else { 0 })
                        + (if loc_ok { 15 } else { 0 })
                        + (if edu_ok { 15 } else { 0 })
                        + (if exp_ok { 10 } else { 0 })
                        + (if skills_ok { 10 } else { 0 });
                    total_score += score;

                    let warns: Vec<&str> = parsed
                        .audit_flags
                        .iter()
                        .filter(|f| f.severity == AuditSeverity::Warning)
                        .map(|f| f.code.as_str())
                        .collect();

                    println!(
                        "  {file_name:<35} | [{score:3}/100] | {method:<10} | {:5} chars | name={name:?} | email={:?} | phone={:?} | loc={:?} | edu={:?} | exp={:?} | warns={warns:?}",
                        raw_text.len(),
                        parsed.email.as_deref().unwrap_or("-"),
                        parsed.phone.as_deref().unwrap_or("-"),
                        parsed.location.as_deref().unwrap_or("-"),
                        parsed.educations.first().map(|e| e.canonical.as_str()).unwrap_or("-"),
                        parsed.total_experience_years,
                    );
                }
                Err(err) => {
                    println!("  {file_name:<35} | FAILED: {err}");
                }
            }
        }
        println!(
            "  => {label} avg score: {:.1}/100 | total: {batch_elapsed:.2}s ({:.2}s/file)",
            total_score as f32 / targets.len() as f32,
            batch_elapsed / targets.len() as f32,
        );
    }
}

#[test]
fn test_commit_reviewed_resumes_checked_staging_and_duplicates() {
    use localats_core::services::resume::{
        commit_reviewed_resumes_checked, get_resume_staging_dir, CommitResumeItem,
    };

    let db = Database::open_in_memory().expect("in-memory db");

    // 1. require_staged_dir = true rejects paths outside the staging directory and path traversal
    let outside_file = std::env::temp_dir().join(format!("outside_{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&outside_file, "John Doe\njohn@example.com\n").unwrap();

    let staging_dir = get_resume_staging_dir().expect("staging dir");
    let traversal_path = staging_dir
        .join("..")
        .join(outside_file.file_name().unwrap());

    let make_item = |path: &Path, email: &str, update_if_duplicate: bool| CommitResumeItem {
        staged_path: path.to_string_lossy().to_string(),
        file_name: "john_doe.txt".to_string(),
        first_name: "John".to_string(),
        last_name: "Doe".to_string(),
        email: Some(email.to_string()),
        phone: None,
        linkedin_url: None,
        current_title: Some("Backend Engineer".to_string()),
        current_company: None,
        location: None,
        highest_education: None,
        educations: vec![],
        experiences: vec![],
        total_experience_years: None,
        additional_links: vec![],
        certifications: vec![],
        languages: vec![],
        tags: Some("Rust".to_string()),
        update_if_duplicate,
        raw_text: Some("John Doe\njohn@example.com\nRust Backend Engineer".to_string()),
        parse_method: Some("text".to_string()),
    };

    let res_outside = commit_reviewed_resumes_checked(
        &db,
        &[make_item(&outside_file, "john@example.com", false)],
        None,
        None,
        true,
    );
    assert_eq!(res_outside.created, 0);
    assert_eq!(res_outside.errors.len(), 1);
    assert!(
        res_outside.errors[0].contains("invalid or expired staged file reference"),
        "unexpected error: {:?}",
        res_outside.errors
    );

    let res_traversal = commit_reviewed_resumes_checked(
        &db,
        &[make_item(&traversal_path, "john@example.com", false)],
        None,
        None,
        true,
    );
    assert_eq!(res_traversal.created, 0);
    assert_eq!(res_traversal.errors.len(), 1);
    assert!(
        res_traversal.errors[0].contains("invalid or expired staged file reference"),
        "unexpected traversal error: {:?}",
        res_traversal.errors
    );

    // 2. Duplicate skip vs update when require_staged_dir = false
    let email = format!("john.{}@example.com", uuid::Uuid::new_v4());
    let first = commit_reviewed_resumes_checked(
        &db,
        &[make_item(&outside_file, &email, false)],
        Some("direct"),
        None,
        false,
    );
    assert_eq!(first.created, 1, "errors: {:?}", first.errors);
    assert_eq!(first.updated, 0);
    assert_eq!(first.skipped, 0);

    let second_skip = commit_reviewed_resumes_checked(
        &db,
        &[make_item(&outside_file, &email, false)],
        Some("direct"),
        None,
        false,
    );
    assert_eq!(second_skip.created, 0);
    assert_eq!(second_skip.updated, 0);
    assert_eq!(second_skip.skipped, 1);

    let mut update_item = make_item(&outside_file, &email, true);
    update_item.current_title = Some("Staff Backend Engineer".to_string());
    let third_update =
        commit_reviewed_resumes_checked(&db, &[update_item], Some("direct"), None, false);
    assert_eq!(third_update.created, 0);
    assert_eq!(third_update.updated, 1);
    assert_eq!(third_update.skipped, 0);

    let updated_profile = db.get_candidate_by_email(&email).unwrap().unwrap();
    assert_eq!(
        updated_profile.current_title.as_deref(),
        Some("Staff Backend Engineer")
    );

    let _ = std::fs::remove_file(&outside_file);
}
