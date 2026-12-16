use anyhow::Result;
use localats_core::db::Database;
use localats_core::models::{
    NewCandidateProfile, NewClient, NewJob, NewJobApplication, UpdateCandidateProfile,
};

#[test]
fn test_database_lifecycle_and_multi_client_workflow() -> Result<()> {
    let db = Database::open_in_memory()?;

    // 1. Create client
    let client = db.create_client(&NewClient {
        name: "Acme Corp".to_string(),
        website: Some("https://acme.example.com".to_string()),
        contact_name: Some("Jane Smith".to_string()),
        contact_email: Some("jane@acme.example.com".to_string()),
        contact_phone: Some("+91 98111 22334".to_string()),
        fee_percentage: Some(20.0),
        notes: Some("Strict 30-day candidate exclusivity".to_string()),
    })?;
    assert_eq!(client.name, "Acme Corp");
    assert_eq!(client.fee_percentage, Some(20.0));

    // 2. Create job under client (verifying INR default currency)
    let job = db.create_job(&NewJob {
        client_id: client.id,
        title: "Staff Backend Engineer".to_string(),
        department: Some("Core Platform".to_string()),
        location: Some("Bangalore (Hybrid)".to_string()),
        employment_type: None, // Defaults to FullTime
        salary_min: Some(3500000.0),
        salary_max: Some(5000000.0),
        currency: None, // Defaults to "INR"
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: Some("Lead distributed systems and Rust microservices".to_string()),
        pipeline_stages: None,
        save_as_client_default: None,
    })?;
    assert_eq!(job.currency, "INR");
    assert_eq!(job.client_id, client.id);

    // 3. Verify auto-generated pipeline stages
    let stages = db.list_stages_for_job(job.id)?;
    assert_eq!(stages.len(), 7);
    assert_eq!(stages[0].name, "Applied");
    assert_eq!(stages[0].position, 0);
    assert_eq!(stages[1].name, "Screening");
    assert_eq!(stages[1].position, 1);
    assert_eq!(stages[2].name, "Interview");
    assert_eq!(stages[2].position, 2);

    // 4. Create candidate in global talent pool
    let candidate = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Hardik".to_string(),
        last_name: "Sheth".to_string(),
        email: Some("hardik.sheth@example.com".to_string()),
        phone: Some("+91 90330 42842".to_string()),
        linkedin_url: Some("https://linkedin.com/in/hardiksheth".to_string()),
        current_company: Some("Fintech Corp".to_string()),
        current_title: Some("Senior Systems Architect".to_string()),
        source: Some("naukri".to_string()),
        tags: Some("Rust, Distributed Systems, High Throughput".to_string()),
        notes: Some("Open to relocate to Bangalore".to_string()),
        ..Default::default()
    })?;
    assert_eq!(candidate.full_name(), "Hardik Sheth");

    // 5. Submit candidate to job (Talent Pool -> Job Application)
    let screening_stage = &stages[1];
    let application = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id,
        candidate_profile_id: candidate.id,
        current_stage_id: Some(screening_stage.id),
        stage_position: Some(0),
        rating: Some(5),
        status: Some("active".to_string()),
    })?;
    assert_eq!(application.current_stage_id, Some(screening_stage.id));

    // 6. Verify cross-job submissions for candidate
    let submissions = db.list_submissions_for_candidate(candidate.id)?;
    assert_eq!(submissions.len(), 1);
    assert_eq!(submissions[0].client_name, "Acme Corp");
    assert_eq!(submissions[0].job_title, "Staff Backend Engineer");
    assert_eq!(submissions[0].stage_name, Some("Screening".to_string()));

    // 7. Verify board cards for the job's Kanban view
    let cards = db.list_board_cards_for_job(job.id)?;
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].full_name, "Hardik Sheth");
    assert_eq!(cards[0].rating, Some(5));

    // 8. Test stage movement (e.g., Screening -> Client Interview)
    let interview_stage = &stages[2];
    db.move_candidate_stage(application.id, interview_stage.id, 0)?;

    let updated_submissions = db.list_submissions_for_candidate(candidate.id)?;
    assert_eq!(updated_submissions[0].stage_name, Some("Interview".to_string()));

    // 9. Add resume and test FTS5 search
    db.add_resume(
        candidate.id,
        "Hardik_Sheth_CV.pdf",
        "/data/resumes/hardik_sheth.pdf",
        Some(102400),
        Some("Deep experience with Tokio asynchronous runtime, Raft consensus, and microservices in Rust."),
    )?;

    // Search by keyword inside resume text
    let fts_results = db.search_candidates_fts("asynchronous", 10)?;
    assert_eq!(fts_results.len(), 1);
    assert_eq!(fts_results[0].id, candidate.id);

    // Verify FTS5 snippet preview and submission count in Talent Pool query
    let pool_hits = db.query_talent_pool("asynchronous", None, 10, None)?;
    assert_eq!(pool_hits.len(), 1);
    assert_eq!(pool_hits[0].submission_count, 1);
    let snippet = pool_hits[0].cv_snippet.as_deref().expect("expected cv_snippet");
    assert!(snippet.contains("[[asynchronous]]"), "unexpected snippet: {snippet}");

    // Search by keyword in name or tags
    let name_search = db.search_candidates_fts("Hardik", 10)?;
    assert_eq!(name_search.len(), 1);

    // 10. Verify vertical card position preservation on reorder & cross-stage drop
    let cand2 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Priya".to_string(),
        last_name: "Nair".to_string(),
        email: Some("priya.nair@example.com".to_string()),
        phone: None,
        linkedin_url: None,
        current_company: None,
        current_title: Some("Systems Engineer".to_string()),
        source: Some("direct".to_string()),
        tags: None,
        notes: None,
        ..Default::default()
    })?;
    let cand3 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Rohan".to_string(),
        last_name: "Verma".to_string(),
        email: Some("rohan.verma@example.com".to_string()),
        phone: None,
        linkedin_url: None,
        current_company: None,
        current_title: Some("Backend Lead".to_string()),
        source: Some("direct".to_string()),
        tags: None,
        notes: None,
        ..Default::default()
    })?;

    let app2 = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id,
        candidate_profile_id: cand2.id,
        current_stage_id: Some(interview_stage.id),
        stage_position: Some(1),
        rating: Some(4),
        status: Some("active".to_string()),
    })?;
    let app3 = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id,
        candidate_profile_id: cand3.id,
        current_stage_id: Some(interview_stage.id),
        stage_position: Some(2),
        rating: Some(5),
        status: Some("active".to_string()),
    })?;

    // Move app3 to position 0 (top of Client Interview)
    db.move_candidate_stage(app3.id, interview_stage.id, 0)?;
    let ordered: Vec<i64> = db
        .list_board_cards_for_job(job.id)?
        .into_iter()
        .filter(|c| c.stage_id == interview_stage.id)
        .map(|c| c.application_id)
        .collect();
    assert_eq!(ordered, vec![app3.id, application.id, app2.id]);

    // Move app2 to index 1 (middle)
    db.move_candidate_stage(app2.id, interview_stage.id, 1)?;
    let ordered_mid: Vec<i64> = db
        .list_board_cards_for_job(job.id)?
        .into_iter()
        .filter(|c| c.stage_id == interview_stage.id)
        .map(|c| c.application_id)
        .collect();
    assert_eq!(ordered_mid, vec![app3.id, app2.id, application.id]);

    Ok(())
}

#[test]
fn test_file_backed_wal_concurrent_reads_and_writes() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("wal_concurrency.db");
    let db = Database::open(&db_path)?;

    let seed_client = db.create_client(&NewClient {
        name: "Initial WAL Client".to_string(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    assert_eq!(db.get_client(seed_client.id)?.map(|c| c.name), Some("Initial WAL Client".to_string()));

    let writer_db = db.clone();
    let reader_db = db.clone();

    let writer_handle = std::thread::spawn(move || -> anyhow::Result<()> {
        for i in 0..10 {
            writer_db.create_candidate_profile(&NewCandidateProfile {
                first_name: format!("Cand{i}"),
                last_name: "Wal".to_string(),
                email: Some(format!("cand{i}@wal.example.com")),
                phone: None,
                linkedin_url: None,
                current_company: None,
                current_title: Some("Rust Engineer".to_string()),
                source: Some("direct".to_string()),
                tags: Some("Rust, SQLite".to_string()),
                notes: None,
                ..Default::default()
            })?;
        }
        Ok(())
    });

    let reader_handle = std::thread::spawn(move || -> anyhow::Result<()> {
        for _ in 0..20 {
            let clients = reader_db.list_clients()?;
            assert!(!clients.is_empty());
            let _ = reader_db.query_talent_pool("Rust", None, 50, None)?;
        }
        Ok(())
    });

    writer_handle.join().expect("writer thread panicked")?;
    reader_handle.join().expect("reader thread panicked")?;

    let all_candidates = db.list_candidate_profiles(None)?;
    assert_eq!(all_candidates.len(), 10);
    let hits = db.search_candidates_fts("Rust", 20)?;
    assert_eq!(hits.len(), 10);

    Ok(())
}

#[test]
fn test_update_multiple_candidates_without_email() -> anyhow::Result<()> {
    let db = Database::open_in_memory()?;

    let c1 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Alice".to_string(),
        last_name: "One".to_string(),
        email: None,
        ..Default::default()
    })?;
    let c2 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Bob".to_string(),
        last_name: "Two".to_string(),
        email: Some("   ".to_string()),
        ..Default::default()
    })?;

    assert_eq!(c1.email, None);
    assert_eq!(c2.email, None);

    let updated_c1 = db.update_candidate_profile(
        c1.id,
        &UpdateCandidateProfile {
            first_name: "Alice".to_string(),
            last_name: "Updated".to_string(),
            email: Some("".to_string()),
            tags: Some("Rust".to_string()),
            ..Default::default()
        },
    )?;
    let updated_c2 = db.update_candidate_profile(
        c2.id,
        &UpdateCandidateProfile {
            first_name: "Bob".to_string(),
            last_name: "Updated".to_string(),
            email: Some("   ".to_string()),
            notes: Some("No email yet".to_string()),
            ..Default::default()
        },
    )?;

    assert_eq!(updated_c1.email, None);
    assert_eq!(updated_c1.last_name, "Updated");
    assert_eq!(updated_c2.email, None);
    assert_eq!(updated_c2.notes.as_deref(), Some("No email yet"));

    Ok(())
}
