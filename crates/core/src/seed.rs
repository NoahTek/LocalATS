use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};

use crate::db::{new_uuid_v7, now_sync_timestamp, Database};
use crate::models::{NewCandidateProfile, NewClient, NewJob, NewJobApplication};

const DEFAULT_MIDDLE_STAGES: &[(&str, &str)] = &[
    ("Screening", "screening"),
    ("Interview", "interview"),
    ("Shortlisted", "shortlisted"),
    ("Offer", "offer"),
];

fn resolve_or_create_source_id_tx(tx: &Connection, source: &str) -> Result<String> {
    let trimmed = source.trim();
    let key = if trimmed.is_empty() {
        "direct"
    } else {
        trimmed
    };
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM candidate_sources WHERE key = ?1 AND deleted_at IS NULL",
            params![key],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = new_uuid_v7();
    let now = now_sync_timestamp();
    tx.execute(
        "INSERT INTO candidate_sources (id, key, label, is_default, created_at, updated_at) VALUES (?1, ?2, ?3, 0, ?4, ?4)",
        params![&id, key, key, &now],
    )?;
    Ok(id)
}

fn insert_client_tx(tx: &Connection, client: &NewClient) -> Result<String> {
    let id = new_uuid_v7();
    tx.execute(
        r#"
        INSERT INTO clients (id, name, website, contact_name, contact_email, contact_phone, fee_percentage, notes)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        "#,
        params![
            &id,
            client.name,
            client.website,
            client.contact_name,
            client.contact_email,
            client.contact_phone,
            client.fee_percentage,
            client.notes,
        ],
    )?;
    Ok(id)
}

fn insert_job_with_stages_tx(
    tx: &Connection,
    job: &NewJob,
) -> Result<(String, Vec<(String, String)>)> {
    let now = now_sync_timestamp();
    let employment_type = job.employment_type.clone().unwrap_or_default().to_string();
    let status = job.status.clone().unwrap_or_default().to_string();
    let currency = job.currency.clone().unwrap_or_else(|| "INR".to_string());
    let client_fee: Option<f64> = tx
        .query_row(
            "SELECT fee_percentage FROM clients WHERE id = ?1 AND deleted_at IS NULL",
            params![job.client_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow!("Client {} not found", job.client_id))?;
    let effective_fee = job.fee_percentage.or(client_fee);

    let job_id = new_uuid_v7();
    tx.execute(
        r#"
        INSERT INTO jobs (id, client_id, title, department, location, employment_type, salary_min, salary_max, currency, fee_percentage, status, description, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)
        "#,
        params![
            &job_id,
            job.client_id,
            job.title,
            job.department,
            job.location,
            employment_type,
            job.salary_min,
            job.salary_max,
            currency,
            effective_fee,
            status,
            job.description,
            &now,
        ],
    )?;

    let mut stages = Vec::with_capacity(DEFAULT_MIDDLE_STAGES.len() + 3);
    let applied_id = new_uuid_v7();
    tx.execute(
        "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![&applied_id, &job_id, "Applied", 0i32, "applied", &now],
    )?;
    stages.push((applied_id, "Applied".to_string()));

    for (idx, (name, stage_type)) in DEFAULT_MIDDLE_STAGES.iter().enumerate() {
        let stage_id = new_uuid_v7();
        tx.execute(
            "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![&stage_id, &job_id, name, (idx + 1) as i32, stage_type, &now],
        )?;
        stages.push((stage_id, (*name).to_string()));
    }

    let end_pos = (DEFAULT_MIDDLE_STAGES.len() + 1) as i32;
    let hired_id = new_uuid_v7();
    tx.execute(
        "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![&hired_id, &job_id, "Hired", end_pos, "hired", &now],
    )?;
    stages.push((hired_id, "Hired".to_string()));

    let rejected_id = new_uuid_v7();
    tx.execute(
        "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![&rejected_id, &job_id, "Rejected", end_pos + 1, "rejected", &now],
    )?;
    stages.push((rejected_id, "Rejected".to_string()));

    Ok((job_id, stages))
}

fn insert_candidate_tx(tx: &Connection, p: &NewCandidateProfile) -> Result<String> {
    let source = p
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("direct");
    let source_id = resolve_or_create_source_id_tx(tx, source)?;
    let normalized_email = p
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_lowercase);

    let id = new_uuid_v7();
    let now = now_sync_timestamp();
    tx.execute(
        r#"
        INSERT INTO candidate_profiles (id, first_name, last_name, email, phone, linkedin_url, current_company, current_title, location, highest_education, educations_json, total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, source, source_id, tags, notes, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?21)
        "#,
        params![
            &id,
            p.first_name,
            p.last_name,
            normalized_email,
            p.phone,
            p.linkedin_url,
            p.current_company,
            p.current_title,
            p.location,
            p.highest_education,
            p.educations_json,
            p.total_experience_years,
            p.experiences_json,
            p.additional_links_json,
            p.certifications_json,
            p.languages_json,
            source,
            source_id,
            p.tags,
            p.notes,
            &now,
        ],
    )?;

    Database::sync_candidate_tags_from_profile_tx(tx, &id)?;
    Database::sync_candidate_fts_tx(tx, &id)?;
    Ok(id)
}

fn insert_resume_tx(
    tx: &Connection,
    candidate_profile_id: &str,
    file_name: &str,
    file_path: &str,
    file_size: Option<i64>,
    raw_text: Option<&str>,
) -> Result<()> {
    let id = new_uuid_v7();
    let now = now_sync_timestamp();
    let has_local = if file_path.trim().is_empty() { 0 } else { 1 };
    tx.execute(
        r#"
        INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, file_size, raw_text, has_local, uploaded_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
        "#,
        params![&id, candidate_profile_id, file_name, file_path, file_size, raw_text, has_local, &now],
    )?;
    Database::sync_candidate_fts_tx(tx, candidate_profile_id)?;
    Ok(())
}

fn insert_application_tx(tx: &Connection, app: &NewJobApplication) -> Result<()> {
    let id = new_uuid_v7();
    let now = now_sync_timestamp();
    let status = app.status.as_deref().unwrap_or("active");
    let stage_position = app.stage_position.unwrap_or(0);
    tx.execute(
        r#"
        INSERT INTO job_applications (id, job_id, candidate_profile_id, current_stage_id, stage_position, rating, status, applied_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
        "#,
        params![
            &id,
            app.job_id,
            app.candidate_profile_id,
            app.current_stage_id,
            stage_position,
            app.rating,
            status,
            &now,
        ],
    )?;
    Ok(())
}

fn insert_note_tx(
    tx: &Connection,
    candidate_profile_id: &str,
    job_application_id: Option<&str>,
    content: &str,
    pinned: bool,
) -> Result<()> {
    let id = new_uuid_v7();
    let now = now_sync_timestamp();
    tx.execute(
        r#"
        INSERT INTO candidate_notes (id, candidate_profile_id, job_application_id, content, pinned, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
        "#,
        params![&id, candidate_profile_id, job_application_id, content, pinned as i64, &now],
    )?;
    Ok(())
}

/// Seed demo recruiter data on first launch when the database is empty.
pub fn seed_sample_data_if_empty(db: &Database) -> Result<()> {
    db.with_write_tx(|tx| {
        let has_clients: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM clients WHERE deleted_at IS NULL)",
            [],
            |r| r.get(0),
        )?;
        let has_jobs: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE deleted_at IS NULL)",
            [],
            |r| r.get(0),
        )?;
        if has_clients || has_jobs {
            return Ok(());
        }

        let itc_id = insert_client_tx(
            tx,
            &NewClient {
                name: "ITC Limited".to_string(),
                website: Some("https://www.itcportal.com".to_string()),
                contact_name: Some("Ramesh Kumar".to_string()),
                contact_email: Some("ramesh.kumar@itc.in".to_string()),
                contact_phone: Some("+91 98765 43210".to_string()),
                fee_percentage: Some(15.0),
                notes: Some("Prefers FMCG and supply chain experience.".to_string()),
            },
        )?;

        let acme_id = insert_client_tx(
            tx,
            &NewClient {
                name: "Acme Corp".to_string(),
                website: Some("https://acme.example.com".to_string()),
                contact_name: Some("Jane Smith".to_string()),
                contact_email: Some("jane@acme.example.com".to_string()),
                contact_phone: Some("+91 98111 22334".to_string()),
                fee_percentage: Some(20.0),
                notes: Some("Fast 2-week turnaround on candidates.".to_string()),
            },
        )?;

        let (job1_id, stages1) = insert_job_with_stages_tx(
            tx,
            &NewJob {
                client_id: itc_id,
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
            },
        )?;

        let (job2_id, stages2) = insert_job_with_stages_tx(
            tx,
            &NewJob {
                client_id: acme_id,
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
            },
        )?;

        let c1_id = insert_candidate_tx(
            tx,
            &NewCandidateProfile {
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
            },
        )?;

        let c2_id = insert_candidate_tx(
            tx,
            &NewCandidateProfile {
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
            },
        )?;

        let c3_id = insert_candidate_tx(
            tx,
            &NewCandidateProfile {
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
            },
        )?;

        let c4_id = insert_candidate_tx(
            tx,
            &NewCandidateProfile {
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
                    "Expert in high-throughput distributed systems and asynchronous services."
                        .to_string(),
                ),
                ..Default::default()
            },
        )?;

        let _c5_id = insert_candidate_tx(
            tx,
            &NewCandidateProfile {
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
            },
        )?;

        let hardik_sample_cv = "\
Hardik Sheth
Senior Marketing Lead | Retail Brands Ltd | Mumbai
Email: hardiksh12@gmail.com | Phone: +91 90330 42842

Summary:
7 years of experience in FMCG brand strategy, ATL/BTL trade marketing, and national product launches.";
        insert_resume_tx(
            tx,
            &c1_id,
            "Hardik_Sheth_CV.pdf",
            "",
            Some(hardik_sample_cv.len() as i64),
            Some(hardik_sample_cv),
        )?;

        let saurabh_sample_cv = "\
Saurabh Bankar
Backend Developer | Tech Cloud Corp | Bangalore
Email: bankarsaurabh1712@gmail.com | Phone: +91 95185 05749

Summary:
Distributed systems engineer specializing in Rust, Python, AWS, and PostgreSQL.";
        insert_resume_tx(
            tx,
            &c4_id,
            "Naukri_BankarSaurabh.pdf",
            "",
            Some(saurabh_sample_cv.len() as i64),
            Some(saurabh_sample_cv),
        )?;

        let default_stage1 = stages1
            .first()
            .ok_or_else(|| anyhow!("job {} has no pipeline stages", job1_id))?;
        let screening1 = stages1
            .iter()
            .find(|(_, name)| name == "Screening")
            .unwrap_or(default_stage1);
        let interview1 = stages1
            .iter()
            .find(|(_, name)| name == "Interview")
            .unwrap_or(default_stage1);

        insert_application_tx(
            tx,
            &NewJobApplication {
                job_id: job1_id.clone(),
                candidate_profile_id: c1_id.clone(),
                current_stage_id: Some(screening1.0.clone()),
                stage_position: Some(0),
                rating: Some(5),
                status: Some("active".to_string()),
            },
        )?;

        insert_application_tx(
            tx,
            &NewJobApplication {
                job_id: job1_id.clone(),
                candidate_profile_id: c2_id,
                current_stage_id: Some(screening1.0.clone()),
                stage_position: Some(1),
                rating: Some(4),
                status: Some("active".to_string()),
            },
        )?;

        insert_application_tx(
            tx,
            &NewJobApplication {
                job_id: job1_id,
                candidate_profile_id: c3_id,
                current_stage_id: Some(interview1.0.clone()),
                stage_position: Some(0),
                rating: Some(4),
                status: Some("active".to_string()),
            },
        )?;

        let default_stage2 = stages2
            .first()
            .ok_or_else(|| anyhow!("job {} has no pipeline stages", job2_id))?;
        let screening2 = stages2
            .iter()
            .find(|(_, name)| name == "Screening")
            .unwrap_or(default_stage2);
        let interview2 = stages2
            .iter()
            .find(|(_, name)| name == "Interview")
            .unwrap_or(default_stage2);

        insert_application_tx(
            tx,
            &NewJobApplication {
                job_id: job2_id.clone(),
                candidate_profile_id: c4_id.clone(),
                current_stage_id: Some(screening2.0.clone()),
                stage_position: Some(0),
                rating: Some(5),
                status: Some("active".to_string()),
            },
        )?;

        insert_application_tx(
            tx,
            &NewJobApplication {
                job_id: job2_id,
                candidate_profile_id: c1_id.clone(),
                current_stage_id: Some(interview2.0.clone()),
                stage_position: Some(0),
                rating: Some(4),
                status: Some("active".to_string()),
            },
        )?;

        insert_note_tx(
            tx,
            &c1_id,
            None,
            "Initial recruiter screening completed. Excellent track record in brand building and GTM.",
            false,
        )?;
        insert_note_tx(
            tx,
            &c4_id,
            None,
            "Backend architecture interview passed: deep understanding of distributed systems, concurrency, and SQLite WAL.",
            false,
        )?;

        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_populates_complete_sample_data_and_is_idempotent() -> Result<()> {
        let db = Database::open_in_memory()?;
        seed_sample_data_if_empty(&db)?;

        assert_eq!(db.list_clients()?.len(), 2);
        assert_eq!(db.list_jobs(None)?.len(), 2);
        assert_eq!(db.list_candidate_profiles(None)?.len(), 5);
        assert!(!db.list_tags()?.is_empty());

        db.with_write_tx(|tx| {
            let resumes: i64 =
                tx.query_row("SELECT COUNT(*) FROM candidate_resumes", [], |r| r.get(0))?;
            let apps: i64 =
                tx.query_row("SELECT COUNT(*) FROM job_applications", [], |r| r.get(0))?;
            let notes: i64 =
                tx.query_row("SELECT COUNT(*) FROM candidate_notes", [], |r| r.get(0))?;
            let fts_rows: i64 =
                tx.query_row("SELECT COUNT(*) FROM candidate_search_fts", [], |r| {
                    r.get(0)
                })?;
            assert_eq!(resumes, 2);
            assert_eq!(apps, 5);
            assert_eq!(notes, 2);
            assert_eq!(fts_rows, 5);
            Ok(())
        })?;

        // Second call must be a no-op.
        seed_sample_data_if_empty(&db)?;
        assert_eq!(db.list_clients()?.len(), 2);
        assert_eq!(db.list_candidate_profiles(None)?.len(), 5);
        Ok(())
    }

    #[test]
    fn seeded_sample_resumes_report_no_missing_files_in_local_audit() -> Result<()> {
        let db = Database::open_in_memory()?;
        seed_sample_data_if_empty(&db)?;
        let resume_dir = tempfile::tempdir()?;
        let att_dir = tempfile::tempdir()?;
        let report = db.audit_storage(
            crate::services::storage::StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
        )?;
        assert_eq!(report.missing_count, 0);
        assert!(report.entries.is_empty());
        Ok(())
    }

    #[test]
    fn seed_rolls_back_entire_transaction_on_error() -> Result<()> {
        let db = Database::open_in_memory()?;
        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_seed_note BEFORE INSERT ON candidate_notes
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated note failure');
                 END;",
            )?;
            Ok(())
        })?;

        let err = seed_sample_data_if_empty(&db).expect_err("seed must propagate insert errors");
        assert!(
            err.to_string().contains("simulated note failure"),
            "unexpected error: {err}"
        );

        assert_eq!(db.list_clients()?.len(), 0);
        assert_eq!(db.list_jobs(None)?.len(), 0);
        assert_eq!(db.list_candidate_profiles(None)?.len(), 0);
        db.with_write_tx(|tx| {
            let resumes: i64 =
                tx.query_row("SELECT COUNT(*) FROM candidate_resumes", [], |r| r.get(0))?;
            let apps: i64 =
                tx.query_row("SELECT COUNT(*) FROM job_applications", [], |r| r.get(0))?;
            let notes: i64 =
                tx.query_row("SELECT COUNT(*) FROM candidate_notes", [], |r| r.get(0))?;
            let stages: i64 =
                tx.query_row("SELECT COUNT(*) FROM pipeline_stages", [], |r| r.get(0))?;
            assert_eq!(resumes, 0);
            assert_eq!(apps, 0);
            assert_eq!(notes, 0);
            assert_eq!(stages, 0);
            Ok(())
        })?;
        Ok(())
    }
}
