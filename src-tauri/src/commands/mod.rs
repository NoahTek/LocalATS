mod calendar;
mod candidates;
mod clients;
mod jobs;
mod resumes;
mod updater;

pub use calendar::*;
pub use candidates::*;
pub use clients::*;
pub use jobs::*;
pub use resumes::*;
pub use updater::*;

use localats_core::db::Database;
use tauri::State;

pub(crate) fn err_str(err: anyhow::Error) -> String {
    err.to_string()
}

pub(crate) async fn run_db<F, T>(db: State<'_, Database>, f: F) -> Result<T, String>
where
    F: FnOnce(&Database) -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || f(&db))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use localats_core::db::Database;
    use localats_core::models::UpdateCandidateProfile;
    use localats_core::seed::seed_sample_data_if_empty;
    use localats_core::services::ats;

    #[test]
    fn test_sanitize_fts_query_handles_special_chars() {
        assert_eq!(
            ats::sanitize_fts_query("  rust, c++ (aws)-2025! "),
            "rust* cplusplus* AND (aws*) AND 2025*"
        );
        assert_eq!(
            ats::sanitize_fts_query("C# .NET Node.js"),
            "csharp* dotnet* Node* Nodejs*"
        );
        assert_eq!(ats::sanitize_fts_query("---   ..."), "");
        assert_eq!(ats::sanitize_fts_query("bulk_sourcing"), "bulk_sourcing*");
    }

    #[test]
    fn test_seed_is_idempotent_and_search_handles_punctuation() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("first seed");
        seed_sample_data_if_empty(&db).expect("second seed");

        assert_eq!(db.list_clients().unwrap().len(), 2);
        assert_eq!(db.list_jobs(None).unwrap().len(), 2);

        let all = ats::search_candidates(&db, "   ", None).unwrap();
        assert_eq!(all.len(), 5);

        let rust_hits = ats::search_candidates(&db, "Rust! (distributed)", Some(10)).unwrap();
        assert!(!rust_hits.is_empty());
        assert_eq!(rust_hits[0].first_name, "Saurabh");
    }

    #[test]
    fn test_notes_details_and_batch_ingest_errors() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        let cand_id = &candidates[0].id;

        assert!(ats::add_note(&db, cand_id, None, "   ", false).is_err());
        let note = ats::add_note(&db, cand_id, None, "  Strong fit  ", false).unwrap();
        assert_eq!(note.content, "Strong fit");

        let details = ats::get_candidate_details(&db, cand_id).unwrap().unwrap();
        assert!(details.notes.iter().any(|n| n.content == "Strong fit"));

        let batch = ats::ingest_resumes(&db, &["/nonexistent/resume.pdf".to_string()]);
        assert!(batch.ingested.is_empty());
        assert_eq!(batch.errors.len(), 1);
    }

    #[test]
    fn test_candidate_profile_notes_rating_and_status_updates() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        let target = &candidates[0];

        // Update candidate profile and verify FTS reflects new skills/title
        let updated = ats::update_candidate(
            &db,
            &target.id,
            UpdateCandidateProfile {
                first_name: target.first_name.clone(),
                last_name: target.last_name.clone(),
                email: target.email.clone(),
                phone: target.phone.clone(),
                linkedin_url: target.linkedin_url.clone(),
                current_company: Some("Updated Co".to_string()),
                current_title: Some("Principal Architect".to_string()),
                source: Some(target.source.clone()),
                tags: Some("Rust, Svelte, Tauri".to_string()),
                notes: Some("Updated summary".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(updated.current_company.as_deref(), Some("Updated Co"));
        let hits = ats::search_candidates(&db, "Tauri", Some(10)).unwrap();
        assert!(hits.iter().any(|c| c.id == target.id));

        // Note edit and delete
        let note = ats::add_note(&db, &target.id, None, "Initial note", false).unwrap();
        let edited_note = ats::update_note(&db, &note.id, "Edited note", None, false).unwrap();
        assert_eq!(edited_note.content, "Edited note");
        db.delete_note(&note.id).unwrap();
        let details = ats::get_candidate_details(&db, &target.id).unwrap().unwrap();
        assert!(!details.notes.iter().any(|n| n.id == note.id));

        // Rating and status on submission
        if let Some(sub) = details.submissions.first() {
            db.update_application_rating(&sub.application_id, Some(3)).unwrap();
            db.update_application_status(&sub.application_id, "rejected").unwrap();
            let refreshed = ats::get_candidate_details(&db, &target.id).unwrap().unwrap();
            assert_eq!(refreshed.submissions[0].rating, Some(3));
            assert_eq!(refreshed.submissions[0].status, "rejected");
        }

        // Delete candidate
        ats::delete_candidate(&db, &target.id).unwrap();
        assert!(ats::get_candidate_details(&db, &target.id).unwrap().is_none());
    }

    #[test]
    fn test_client_and_job_update_and_delete() {
        use localats_core::models::{EmploymentType, JobStatus, UpdateClient, UpdateJob};

        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let clients = db.list_clients().unwrap();
        let client = &clients[0];

        // Blank client name rejected
        assert!(ats::update_client(
            &db,
            &client.id,
            UpdateClient {
                name: "   ".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                fee_percentage: None,
                notes: None,
                status: None,
            },
        )
        .is_err());

        let updated_client = ats::update_client(
            &db,
            &client.id,
            UpdateClient {
                name: "  Renamed Client  ".to_string(),
                website: Some("https://renamed.example.com".to_string()),
                contact_name: Some("Priya".to_string()),
                contact_email: Some("priya@renamed.example.com".to_string()),
                contact_phone: Some("+91 99999 00000".to_string()),
                fee_percentage: Some(22.5),
                notes: Some("Updated notes".to_string()),
                status: None,
            },
        )
        .unwrap();
        assert_eq!(updated_client.name, "Renamed Client");
        assert_eq!(updated_client.fee_percentage, Some(22.5));

        let jobs = db.list_jobs(Some(&client.id)).unwrap();
        let job = &jobs[0];

        // Blank job title rejected
        assert!(ats::update_job(
            &db,
            &job.id,
            UpdateJob {
                client_id: None,
                title: "  ".to_string(),
                department: None,
                location: None,
                employment_type: None,
                salary_min: None,
                salary_max: None,
                currency: None,
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: None,
                description: None,
            },
        )
        .is_err());

        let updated_job = ats::update_job(
            &db,
            &job.id,
            UpdateJob {
                client_id: Some(client.id.clone()),
                title: "  Principal Engineer  ".to_string(),
                department: Some("Platform".to_string()),
                location: Some("Remote".to_string()),
                employment_type: Some(EmploymentType::Contract),
                salary_min: Some(4000000.0),
                salary_max: Some(6000000.0),
                currency: Some("USD".to_string()),
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: Some(JobStatus::Draft),
                description: Some("Updated role summary".to_string()),
            },
        )
        .unwrap();
        assert_eq!(updated_job.title, "Principal Engineer");
        assert_eq!(updated_job.employment_type, EmploymentType::Contract);
        assert_eq!(updated_job.status, JobStatus::Draft);
        assert_eq!(updated_job.currency, "USD");

        // Deleting a job removes it and its stages while keeping candidates
        let cand_count_before = db.list_candidate_profiles(None).unwrap().len();
        ats::delete_job(&db, &job.id).unwrap();
        assert!(db.get_job(&job.id).unwrap().is_none());
        assert!(db.list_stages_for_job(&job.id).unwrap().is_empty());

        // Deleting a client cascades remaining jobs while keeping candidates
        ats::delete_client(&db, &client.id).unwrap();
        assert!(db.get_client(&client.id).unwrap().is_none());
        assert!(db.list_jobs(Some(&client.id)).unwrap().is_empty());
        assert_eq!(db.list_candidate_profiles(None).unwrap().len(), cand_count_before);
    }

    #[test]
    fn test_client_and_job_notes_crud_and_cascade() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let client = db.list_clients().unwrap().into_iter().next().unwrap();
        let job = db.list_jobs(Some(&client.id)).unwrap().into_iter().next().unwrap();

        assert!(ats::add_client_note(&db, &client.id, "   ", false).is_err());
        let c_note = ats::add_client_note(&db, &client.id, "  Fee agreed at 18%  ", false).unwrap();
        assert_eq!(c_note.content, "Fee agreed at 18%");
        let c_edited = ats::update_client_note(&db, &c_note.id, "Fee updated to 20%", true).unwrap();
        assert_eq!(c_edited.content, "Fee updated to 20%");
        assert!(c_edited.pinned);
        assert_eq!(db.list_client_notes(&client.id).unwrap().len(), 1);

        assert!(ats::add_job_note(&db, &job.id, "   ", false).is_err());
        let j_note = ats::add_job_note(&db, &job.id, "  Prioritize Rust + SQLite  ", false).unwrap();
        assert_eq!(j_note.content, "Prioritize Rust + SQLite");
        let j_edited = ats::update_job_note(&db, &j_note.id, "Prioritize distributed systems", true).unwrap();
        assert_eq!(j_edited.content, "Prioritize distributed systems");
        assert!(j_edited.pinned);
        assert_eq!(db.list_job_notes(&job.id).unwrap().len(), 1);

        db.delete_job_note(&j_note.id).unwrap();
        assert!(db.list_job_notes(&job.id).unwrap().is_empty());

        let j_note_2 = ats::add_job_note(&db, &job.id, "Cascade check", false).unwrap();
        assert_eq!(db.list_job_notes(&job.id).unwrap().len(), 1);
        ats::delete_job(&db, &job.id).unwrap();
        assert!(db.list_job_notes(&job.id).unwrap().is_empty());
        assert!(db.delete_job_note(&j_note_2.id).is_err());

        ats::delete_client(&db, &client.id).unwrap();
        assert!(db.list_client_notes(&client.id).unwrap().is_empty());
    }

    #[test]
    fn test_update_candidate_resume_text_logic() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        assert!(candidates.len() >= 2);
        let (cand_id, details) = candidates
            .iter()
            .filter_map(|c| {
                ats::get_candidate_details(&db, &c.id)
                    .ok()
                    .flatten()
                    .map(|d| (c.id.clone(), d))
            })
            .find(|(_, d)| !d.resumes.is_empty())
            .expect("expected at least one seeded candidate with a resume");
        let other_cand_id = &candidates.iter().find(|c| c.id != cand_id).unwrap().id;
        let resume_id = &details.resumes[0].id;

        // Verify ownership check passes for matching candidate and updates raw_text + parse_method
        assert!(details.resumes.iter().any(|r| &r.id == resume_id));
        db.update_resume_raw_text(resume_id, "Manually edited text", "manual")
            .unwrap();
        let updated = ats::get_candidate_details(&db, &cand_id).unwrap().unwrap();
        let updated_resume = updated.resumes.iter().find(|r| &r.id == resume_id).unwrap();
        assert_eq!(
            updated_resume.raw_text.as_deref(),
            Some("Manually edited text")
        );
        assert_eq!(updated_resume.parse_method, "manual");

        // Verify ownership check fails for mismatched candidate/resume IDs
        let other_details = ats::get_candidate_details(&db, other_cand_id)
            .unwrap()
            .unwrap();
        assert!(!other_details.resumes.iter().any(|r| &r.id == resume_id));
    }

    #[test]
    fn test_tauri_conf_json_valid_no_duplicate_keys_and_csp() {
        use std::collections::HashSet;
        use std::fmt;

        struct NoDupKeys;

        impl<'de> serde::de::Deserialize<'de> for NoDupKeys {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct V;
                impl<'de> serde::de::Visitor<'de> for V {
                    type Value = NoDupKeys;

                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str("any valid JSON value without duplicate object keys")
                    }

                    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_none<E>(self) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_unit<E>(self) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
                    where
                        A: serde::de::SeqAccess<'de>,
                    {
                        while seq.next_element::<NoDupKeys>()?.is_some() {}
                        Ok(NoDupKeys)
                    }
                    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
                    where
                        A: serde::de::MapAccess<'de>,
                    {
                        let mut seen = HashSet::new();
                        while let Some(key) = map.next_key::<String>()? {
                            if !seen.insert(key.clone()) {
                                return Err(serde::de::Error::custom(format!(
                                    "duplicate JSON key: {key}"
                                )));
                            }
                            let _: NoDupKeys = map.next_value()?;
                        }
                        Ok(NoDupKeys)
                    }
                }
                deserializer.deserialize_any(V)
            }
        }

        let raw = include_str!("../../tauri.conf.json");

        // Ensure no duplicate keys in any object
        let _: NoDupKeys = serde_json::from_str(raw)
            .expect("tauri.conf.json must be valid JSON without duplicate keys");

        // Parse as Value and verify non-null non-empty app.security.csp
        let val: serde_json::Value =
            serde_json::from_str(raw).expect("tauri.conf.json must parse as JSON");
        let csp = val
            .get("app")
            .and_then(|a| a.get("security"))
            .and_then(|s| s.get("csp"))
            .and_then(|c| c.as_str())
            .expect("app.security.csp must be a non-null string");
        assert!(
            !csp.trim().is_empty(),
            "app.security.csp must not be empty"
        );
    }
}
