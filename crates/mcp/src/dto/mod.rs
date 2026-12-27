mod calendar;
mod candidates;
mod clients;
mod common;
mod jobs;
mod notes;
mod pipeline;
mod resumes;
mod taxonomy;

pub use calendar::*;
pub use candidates::*;
pub use clients::*;
pub use common::*;
pub use jobs::*;
pub use notes::*;
pub use pipeline::*;
pub use resumes::*;
pub use taxonomy::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_double_option_and_non_null_patch_deserialization() {
        let req: UpdateClientRequest =
            serde_json::from_str(r#"{"client_id": "1", "website": null, "fee_percentage": 15.0}"#)
                .expect("deserialize update_client");
        assert_eq!(req.client_id, "1");
        assert_eq!(req.name, None);
        assert_eq!(req.website, Some(None));
        assert_eq!(req.contact_name, None);
        assert_eq!(req.fee_percentage, Some(Some(15.0)));

        // Explicit null on non-null field must fail deserialization
        let bad: Result<UpdateClientRequest, _> =
            serde_json::from_str(r#"{"client_id": "1", "name": null}"#);
        assert!(bad.is_err());

        let job_bad: Result<UpdateJobRequest, _> =
            serde_json::from_str(r#"{"job_id": "2", "title": null}"#);
        assert!(job_bad.is_err());

        let cand_bad: Result<UpdateCandidateRequest, _> =
            serde_json::from_str(r#"{"candidate_id": "3", "first_name": null}"#);
        assert!(cand_bad.is_err());

        let event_req: UpdateCalendarEventRequest =
            serde_json::from_str(r#"{"event_id": "4", "ends_at": null, "location": "Zoom"}"#)
                .expect("deserialize update_calendar_event");
        assert_eq!(event_req.ends_at, Some(None));
        assert_eq!(event_req.location, Some(Some("Zoom".to_string())));

        let event_unschedule: UpdateCalendarEventRequest =
            serde_json::from_str(r#"{"event_id": "4", "starts_at": null}"#)
                .expect("deserialize unschedule update_calendar_event");
        assert_eq!(event_unschedule.starts_at, Some(None));
    }

    #[test]
    fn test_truncate_and_slice_utf8_safe() {
        let sample = "héllo🚀world";
        let (trunc, was_trunc) = truncate_chars(sample, 6);
        assert_eq!(trunc, "héllo🚀");
        assert!(was_trunc);

        let (full, was_trunc_full) = truncate_chars(sample, 20);
        assert_eq!(full, sample);
        assert!(!was_trunc_full);

        let (slice, total, has_more) = slice_chars(sample, 5, 3);
        assert_eq!(slice, "🚀wo");
        assert_eq!(total, 11);
        assert!(has_more);
    }

    #[test]
    fn test_delete_confirmation_guard() {
        assert!(require_delete_confirmation(None, "client 1", "jobs").is_err());
        assert!(require_delete_confirmation(Some(false), "client 1", "jobs").is_err());
        assert!(require_delete_confirmation(Some(true), "client 1", "jobs").is_ok());
    }
}
