use anyhow::Result;
use localats_core::db::Database;
use localats_core::models::{
    NewCandidateProfile, NewClient, NewJob, NewJobApplication,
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
        status: None,
        description: Some("Lead distributed systems and Rust microservices".to_string()),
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
    assert_eq!(stages[2].name, "Client Interview");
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
    assert_eq!(updated_submissions[0].stage_name, Some("Client Interview".to_string()));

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

    // Search by keyword in name or tags
    let name_search = db.search_candidates_fts("Hardik", 10)?;
    assert_eq!(name_search.len(), 1);

    Ok(())
}
