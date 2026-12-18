use anyhow::{anyhow, Result};

use crate::db::Database;
use crate::models::{NewCandidateProfile, NewClient, NewJob, NewJobApplication};

/// Seed demo recruiter data on first launch when the database is empty.
pub fn seed_sample_data_if_empty(db: &Database) -> Result<()> {
    let clients = db.list_clients()?;
    let jobs = db.list_jobs(None)?;
    if !clients.is_empty() && !jobs.is_empty() {
        return Ok(());
    }

    let itc = match clients.iter().find(|c| c.name == "ITC Limited").cloned() {
        Some(client) => client,
        None => db.create_client(&NewClient {
            name: "ITC Limited".to_string(),
            website: Some("https://www.itcportal.com".to_string()),
            contact_name: Some("Ramesh Kumar".to_string()),
            contact_email: Some("ramesh.kumar@itc.in".to_string()),
            contact_phone: Some("+91 98765 43210".to_string()),
            fee_percentage: Some(15.0),
            notes: Some("Prefers FMCG and supply chain experience.".to_string()),
        })?,
    };

    let acme = match clients.iter().find(|c| c.name == "Acme Corp").cloned() {
        Some(client) => client,
        None => db.create_client(&NewClient {
            name: "Acme Corp".to_string(),
            website: Some("https://acme.example.com".to_string()),
            contact_name: Some("Jane Smith".to_string()),
            contact_email: Some("jane@acme.example.com".to_string()),
            contact_phone: Some("+91 98111 22334".to_string()),
            fee_percentage: Some(20.0),
            notes: Some("Fast 2-week turnaround on candidates.".to_string()),
        })?,
    };

    let job1 = db.create_job(&NewJob {
        client_id: itc.id,
        title: "Marketing Manager".to_string(),
        department: Some("Marketing".to_string()),
        location: Some("Mumbai (On-site)".to_string()),
        employment_type: None,
        salary_min: Some(1800000.0),
        salary_max: Some(2400000.0),
        currency: Some("INR".to_string()),
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: Some(
            "Brand marketing and trade campaigns across retail FMCG channels.".to_string(),
        ),
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    let job2 = db.create_job(&NewJob {
        client_id: acme.id,
        title: "Staff Backend Engineer".to_string(),
        department: Some("Core Engineering".to_string()),
        location: Some("Bangalore (Hybrid)".to_string()),
        employment_type: None,
        salary_min: Some(4000000.0),
        salary_max: Some(5500000.0),
        currency: Some("INR".to_string()),
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: Some("High-throughput distributed systems in Rust and Go.".to_string()),
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    let c1 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Hardik".to_string(),
        last_name: "Sheth".to_string(),
        email: Some("hardiksh12@gmail.com".to_string()),
        phone: Some("+91 90330 42842".to_string()),
        linkedin_url: Some("https://linkedin.com/in/hardiksheth".to_string()),
        current_company: Some("Retail Brands Ltd".to_string()),
        current_title: Some("Senior Marketing Lead".to_string()),
        source: Some("naukri".to_string()),
        tags: Some("FMCG, Brand Strategy, ATL/BTL, Go-to-Market".to_string()),
        notes: Some("Excellent communicator, 7 years in FMCG brand management.".to_string()),
        ..Default::default()
    })?;

    let c2 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Ankit".to_string(),
        last_name: "Joshi".to_string(),
        email: Some("ajankijoshi@gmail.com".to_string()),
        phone: Some("+91 97171 05547".to_string()),
        linkedin_url: Some("https://linkedin.com/in/ankitjoshi".to_string()),
        current_company: Some("Consumer Goods Global".to_string()),
        current_title: Some("Assistant Brand Manager".to_string()),
        source: Some("direct".to_string()),
        tags: Some("Digital Marketing, Campaigns, Product Launches".to_string()),
        notes: Some("Looking for faster promotion track.".to_string()),
        ..Default::default()
    })?;

    let c3 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Manoj".to_string(),
        last_name: "Regar".to_string(),
        email: Some("manoj.moslpuria23@gmail.com".to_string()),
        phone: Some("+91 77372 09290".to_string()),
        linkedin_url: Some("https://linkedin.com/in/manojregar".to_string()),
        current_company: Some("Packaging Solutions".to_string()),
        current_title: Some("Regional Marketing Executive".to_string()),
        source: Some("naukri".to_string()),
        tags: Some("Trade Marketing, Vendor Operations, FMCG".to_string()),
        notes: Some("Currently based in Jaipur, open to Mumbai.".to_string()),
        ..Default::default()
    })?;

    let c4 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Saurabh".to_string(),
        last_name: "Bankar".to_string(),
        email: Some("bankarsaurabh1712@gmail.com".to_string()),
        phone: Some("+91 95185 05749".to_string()),
        linkedin_url: Some("https://linkedin.com/in/saurabhbankar".to_string()),
        current_company: Some("Tech Cloud Corp".to_string()),
        current_title: Some("Backend Developer".to_string()),
        source: Some("bulk_sourcing".to_string()),
        tags: Some("Rust, Distributed Systems, Python, AWS, PostgreSQL".to_string()),
        notes: Some(
            "Expert in high-throughput distributed systems and asynchronous services.".to_string(),
        ),
        ..Default::default()
    })?;

    let _c5 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Balakumar".to_string(),
        last_name: "S.".to_string(),
        email: Some("balakumarsforce@gmail.com".to_string()),
        phone: Some("+91 82484 20367".to_string()),
        linkedin_url: None,
        current_company: Some("Enterprise Services".to_string()),
        current_title: Some("Salesforce Developer".to_string()),
        source: Some("bulk_sourcing".to_string()),
        tags: Some("Salesforce, Apex, Lightning, LWC".to_string()),
        notes: Some("Bulk ingested from Naukri_BalaKumar[5y_0m].doc".to_string()),
        ..Default::default()
    })?;

    let hardik_sample_cv = "\
Hardik Sheth
Senior Marketing Lead | Retail Brands Ltd | Mumbai
Email: hardiksh12@gmail.com | Phone: +91 90330 42842

Summary:
7 years of experience in FMCG brand strategy, ATL/BTL trade marketing, and national product launches.";
    let _ = db.add_resume(
        c1.id,
        "Hardik_Sheth_CV.pdf",
        "",
        Some(hardik_sample_cv.len() as i64),
        Some(hardik_sample_cv),
    );

    let saurabh_sample_cv = "\
Saurabh Bankar
Backend Developer | Tech Cloud Corp | Bangalore
Email: bankarsaurabh1712@gmail.com | Phone: +91 95185 05749

Summary:
Distributed systems engineer specializing in Rust, Python, AWS, and PostgreSQL.";
    let _ = db.add_resume(
        c4.id,
        "Naukri_BankarSaurabh.pdf",
        "",
        Some(saurabh_sample_cv.len() as i64),
        Some(saurabh_sample_cv),
    );

    let stages1 = db.list_stages_for_job(job1.id)?;
    let default_stage1 = stages1
        .first()
        .ok_or_else(|| anyhow!("job {} has no pipeline stages", job1.id))?;
    let screening1 = stages1
        .iter()
        .find(|s| s.name == "Screening")
        .unwrap_or(default_stage1);
    let interview1 = stages1
        .iter()
        .find(|s| s.name == "Interview")
        .unwrap_or(default_stage1);

    let _ = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job1.id,
        candidate_profile_id: c1.id,
        current_stage_id: Some(screening1.id),
        stage_position: Some(0),
        rating: Some(5),
        status: Some("active".to_string()),
    });

    let _ = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job1.id,
        candidate_profile_id: c2.id,
        current_stage_id: Some(screening1.id),
        stage_position: Some(1),
        rating: Some(4),
        status: Some("active".to_string()),
    });

    let _ = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job1.id,
        candidate_profile_id: c3.id,
        current_stage_id: Some(interview1.id),
        stage_position: Some(0),
        rating: Some(4),
        status: Some("active".to_string()),
    });

    let stages2 = db.list_stages_for_job(job2.id)?;
    let default_stage2 = stages2
        .first()
        .ok_or_else(|| anyhow!("job {} has no pipeline stages", job2.id))?;
    let screening2 = stages2
        .iter()
        .find(|s| s.name == "Screening")
        .unwrap_or(default_stage2);
    let interview2 = stages2
        .iter()
        .find(|s| s.name == "Interview")
        .unwrap_or(default_stage2);

    let _ = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job2.id,
        candidate_profile_id: c4.id,
        current_stage_id: Some(screening2.id),
        stage_position: Some(0),
        rating: Some(5),
        status: Some("active".to_string()),
    });

    let _ = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job2.id,
        candidate_profile_id: c1.id,
        current_stage_id: Some(interview2.id),
        stage_position: Some(0),
        rating: Some(4),
        status: Some("active".to_string()),
    });

    let _ = db.add_note(
        c1.id,
        None,
        "Initial recruiter screening completed. Excellent track record in brand building and GTM.",
        false,
    );
    let _ = db.add_note(
        c4.id,
        None,
        "Backend architecture interview passed: deep understanding of distributed systems, concurrency, and SQLite WAL.",
        false,
    );

    Ok(())
}
