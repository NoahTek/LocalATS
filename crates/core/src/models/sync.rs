use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Maximum number of row changes accepted in a single `apply_sync_push` request.
pub const MAX_PUSH_CHANGES: usize = 5000;

/// Keyset pagination cursor for scanning dirty (`sync_seq = 0`) rows across synced tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyChangeCursor {
    /// Index into `SyncTable::ALL`.
    pub table_index: usize,
    /// Last consumed SQLite `rowid` within `SyncTable::ALL[table_index]`, or `None`
    /// to start from the beginning of that table.
    pub last_rowid: Option<i64>,
}

/// All synced LocalATS tables ordered topologically by foreign-key dependency
/// so parent rows are always applied before child rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncTable {
    // Tier 0: root tables (no foreign keys)
    Clients,
    CandidateSources,
    Tags,
    SkillAliases,
    // Tier 1
    Jobs,
    CandidateProfiles,
    ClientNotes,
    // Tier 2
    PipelineStages,
    JobNotes,
    JobAttachments,
    CandidateResumes,
    CandidateTags,
    // Tier 3
    JobApplications,
    // Tier 4
    CandidateNotes,
    CalendarEvents,
    // Tier 5
    EventNotes,
}

impl SyncTable {
    /// All synced tables in topological FK order (parents before children).
    pub const ALL: &'static [SyncTable] = &[
        SyncTable::Clients,
        SyncTable::CandidateSources,
        SyncTable::Tags,
        SyncTable::SkillAliases,
        SyncTable::Jobs,
        SyncTable::CandidateProfiles,
        SyncTable::ClientNotes,
        SyncTable::PipelineStages,
        SyncTable::JobNotes,
        SyncTable::JobAttachments,
        SyncTable::CandidateResumes,
        SyncTable::CandidateTags,
        SyncTable::JobApplications,
        SyncTable::CandidateNotes,
        SyncTable::CalendarEvents,
        SyncTable::EventNotes,
    ];

    /// SQL table name.
    pub fn as_str(&self) -> &'static str {
        match self {
            SyncTable::Clients => "clients",
            SyncTable::CandidateSources => "candidate_sources",
            SyncTable::Tags => "tags",
            SyncTable::SkillAliases => "skill_aliases",
            SyncTable::Jobs => "jobs",
            SyncTable::CandidateProfiles => "candidate_profiles",
            SyncTable::ClientNotes => "client_notes",
            SyncTable::PipelineStages => "pipeline_stages",
            SyncTable::JobNotes => "job_notes",
            SyncTable::JobAttachments => "job_attachments",
            SyncTable::CandidateResumes => "candidate_resumes",
            SyncTable::CandidateTags => "candidate_tags",
            SyncTable::JobApplications => "job_applications",
            SyncTable::CandidateNotes => "candidate_notes",
            SyncTable::CalendarEvents => "calendar_events",
            SyncTable::EventNotes => "event_notes",
        }
    }

    /// Parse a SQL table name into a `SyncTable`.
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s {
            "clients" => Some(SyncTable::Clients),
            "candidate_sources" => Some(SyncTable::CandidateSources),
            "tags" => Some(SyncTable::Tags),
            "skill_aliases" => Some(SyncTable::SkillAliases),
            "jobs" => Some(SyncTable::Jobs),
            "candidate_profiles" => Some(SyncTable::CandidateProfiles),
            "client_notes" => Some(SyncTable::ClientNotes),
            "pipeline_stages" => Some(SyncTable::PipelineStages),
            "job_notes" => Some(SyncTable::JobNotes),
            "job_attachments" => Some(SyncTable::JobAttachments),
            "candidate_resumes" => Some(SyncTable::CandidateResumes),
            "candidate_tags" => Some(SyncTable::CandidateTags),
            "job_applications" => Some(SyncTable::JobApplications),
            "candidate_notes" => Some(SyncTable::CandidateNotes),
            "calendar_events" => Some(SyncTable::CalendarEvents),
            "event_notes" => Some(SyncTable::EventNotes),
            _ => None,
        }
    }

    /// Topological sort rank (lower applies before higher).
    pub fn topo_rank(&self) -> usize {
        *self as usize
    }

    /// Primary-key column(s) for this table.
    pub fn pk_columns(&self) -> &'static [&'static str] {
        match self {
            SyncTable::SkillAliases => &["surface_form"],
            SyncTable::CandidateTags => &["candidate_profile_id", "tag_id"],
            _ => &["id"],
        }
    }

    /// All columns defined for this table in `schema.sql`.
    pub fn columns(&self) -> &'static [&'static str] {
        match self {
            SyncTable::Clients => &[
                "id",
                "name",
                "website",
                "contact_name",
                "contact_email",
                "contact_phone",
                "fee_percentage",
                "notes",
                "default_pipeline_stages",
                "status",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::CandidateSources => &[
                "id",
                "key",
                "label",
                "is_default",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::Tags => &[
                "id",
                "name",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::SkillAliases => &[
                "surface_form",
                "canonical_name",
                "category",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::Jobs => &[
                "id",
                "client_id",
                "title",
                "department",
                "location",
                "employment_type",
                "salary_min",
                "salary_max",
                "currency",
                "fee_percentage",
                "status",
                "description",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::CandidateProfiles => &[
                "id",
                "first_name",
                "last_name",
                "email",
                "phone",
                "linkedin_url",
                "current_company",
                "current_title",
                "location",
                "highest_education",
                "educations_json",
                "total_experience_years",
                "experiences_json",
                "additional_links_json",
                "certifications_json",
                "languages_json",
                "source",
                "source_id",
                "tags",
                "notes",
                "status",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::ClientNotes => &[
                "id",
                "client_id",
                "content",
                "pinned",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::PipelineStages => &[
                "id",
                "job_id",
                "name",
                "position",
                "stage_type",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::JobNotes => &[
                "id",
                "job_id",
                "content",
                "pinned",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::JobAttachments => &[
                "id",
                "job_id",
                "file_name",
                "file_path",
                "file_size",
                "mime_type",
                "sha256",
                "has_local",
                "has_remote",
                "pending_upload",
                "remote_verified_at",
                "uploaded_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::CandidateResumes => &[
                "id",
                "candidate_profile_id",
                "file_name",
                "file_path",
                "file_size",
                "raw_text",
                "parse_method",
                "sha256",
                "has_local",
                "has_remote",
                "pending_upload",
                "remote_verified_at",
                "uploaded_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::CandidateTags => &[
                "candidate_profile_id",
                "tag_id",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::JobApplications => &[
                "id",
                "job_id",
                "candidate_profile_id",
                "current_stage_id",
                "stage_position",
                "rating",
                "status",
                "applied_at",
                "stage_entered_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::CandidateNotes => &[
                "id",
                "candidate_profile_id",
                "job_application_id",
                "content",
                "pinned",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::CalendarEvents => &[
                "id",
                "title",
                "event_type",
                "status",
                "starts_at",
                "ends_at",
                "all_day",
                "location",
                "description",
                "candidate_profile_id",
                "job_id",
                "job_application_id",
                "client_id",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
            SyncTable::EventNotes => &[
                "id",
                "calendar_event_id",
                "content",
                "pinned",
                "created_at",
                "updated_at",
                "deleted_at",
                "sync_seq",
            ],
        }
    }

    /// True if this table tracks local/remote file blob presence.
    pub fn is_file_backed(&self) -> bool {
        matches!(
            self,
            SyncTable::CandidateResumes | SyncTable::JobAttachments
        )
    }
}

impl fmt::Display for SyncTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SyncTable {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_str_name(s).ok_or_else(|| format!("Unknown sync table: {s}"))
    }
}

/// A single row-level change exchanged during push or pull sync.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncChange {
    pub table: SyncTable,
    /// Canonical primary key (`id`, `surface_form`, or `"{candidate_profile_id}:{tag_id}"` for `candidate_tags`).
    pub id: String,
    /// Row column values keyed by SQL column name.
    pub payload: Map<String, Value>,
    /// UTC LWW timestamp (normalized RFC 3339 on write).
    pub updated_at: String,
    /// Nullable soft-delete tombstone timestamp (UTC RFC 3339 when present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<String>,
    /// Server-assigned monotonic sync cursor (`0` for unsynced local writes).
    #[serde(default)]
    pub sync_seq: i64,
    /// Optional identifier of the device that originated this change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_device_id: Option<String>,
}

/// Batch push request sent from a client device to the server.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncPushRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default)]
    pub changes: Vec<SyncChange>,
}

/// Summary of an LWW conflict where an incoming change was rejected/skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConflict {
    pub table: SyncTable,
    pub id: String,
    pub incoming_updated_at: String,
    pub existing_updated_at: String,
    pub reason: String,
}

/// Server response after merging a `SyncPushRequest`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPushResult {
    pub accepted: usize,
    pub skipped: usize,
    pub server_seq: i64,
    #[serde(default)]
    pub conflicts: Vec<SyncConflict>,
}

/// Paginated pull response returned by the server.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncPullResponse {
    pub changes: Vec<SyncChange>,
    pub next_seq: i64,
    pub has_more: bool,
    pub server_seq: i64,
}

/// Summary returned after applying a pulled batch locally on a client.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncApplyPullResult {
    pub applied: usize,
    pub skipped: usize,
    pub cursor_seq: i64,
    #[serde(default)]
    pub conflicts: Vec<SyncConflict>,
}

fn default_conflict_direction() -> String {
    "push".to_string()
}

/// Persisted record of a quarantined terminal sync conflict (`sync_conflicts` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConflictRecord {
    pub table: SyncTable,
    pub record_id: String,
    pub reason: String,
    pub incoming_updated_at: String,
    pub existing_updated_at: String,
    pub quarantined_at: String,
    #[serde(default = "default_conflict_direction")]
    pub direction: String,
    #[serde(default)]
    pub retry_count: u32,
}

/// Action chosen by a user to resolve a quarantined sync conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncConflictResolution {
    /// Merge a duplicate local row's child references into an existing live row
    /// sharing its natural key, tombstone the duplicate, and clear the conflict.
    MergeIntoExisting,
    /// Discard a quarantined conflict: for pull conflicts drops the queued
    /// incoming change; for push conflicts soft-deletes the duplicate local row
    /// and clears the conflict entry.
    DiscardLocal,
    /// Clear the colliding email on a duplicate `candidate_profiles` row and
    /// re-queue it (`sync_seq = 0`) so both candidates can coexist.
    KeepBothClearEmail,
}

/// Snapshot of sync cursor and pending dirty-row count.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatusInfo {
    pub server_seq: i64,
    pub pending_local_changes: usize,
    #[serde(default)]
    pub quarantined_conflicts: usize,
}
