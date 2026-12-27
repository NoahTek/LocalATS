-- LocalATS Embedded SQLite Schema v7 (WAL Mode + FTS5 + UUIDv7 + LWW Sync)
--
-- Synced entity tables use TEXT UUIDv7 primary keys and include:
--   - updated_at: UTC last-write-wins (LWW) timestamp
--   - deleted_at: nullable soft-delete tombstone timestamp
--   - sync_seq:   server-assigned monotonic cursor (0 = unsynced local write)
-- File-backed tables (candidate_resumes, job_attachments) also track local/remote
-- blob state via sha256, has_local, has_remote, pending_upload, remote_verified_at.

-- 1. Client companies the agency recruits for
CREATE TABLE IF NOT EXISTS clients (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    website TEXT,
    contact_name TEXT,
    contact_email TEXT,
    contact_phone TEXT,
    fee_percentage REAL,
    notes TEXT,
    default_pipeline_stages TEXT,
    status TEXT NOT NULL DEFAULT 'active', -- 'active', 'archived'
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 2. Job requisitions tied to a client
CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY NOT NULL,
    client_id TEXT NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    department TEXT,
    location TEXT,
    employment_type TEXT NOT NULL DEFAULT 'full_time', -- 'full_time', 'contract', 'part_time', 'internship'
    salary_min REAL,
    salary_max REAL,
    currency TEXT NOT NULL DEFAULT 'INR',              -- Defaults to INR
    fee_percentage REAL,
    status TEXT NOT NULL DEFAULT 'open',               -- 'open', 'closed', 'draft', 'archived'
    description TEXT,
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 3. Pipeline stages per job
CREATE TABLE IF NOT EXISTS pipeline_stages (
    id TEXT PRIMARY KEY NOT NULL,
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    position INTEGER NOT NULL,
    stage_type TEXT NOT NULL DEFAULT 'screening',      -- 'applied', 'screening', 'interview', 'shortlisted', 'offer', 'hired', 'rejected'
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 4. Global talent pool candidate bench
CREATE TABLE IF NOT EXISTS candidate_profiles (
    id TEXT PRIMARY KEY NOT NULL,
    first_name TEXT NOT NULL,
    last_name TEXT NOT NULL,
    email TEXT,
    phone TEXT,
    linkedin_url TEXT,
    current_company TEXT,
    current_title TEXT,
    location TEXT,
    highest_education TEXT,
    educations_json TEXT,
    total_experience_years REAL,
    experiences_json TEXT,
    additional_links_json TEXT,
    certifications_json TEXT,
    languages_json TEXT,
    source TEXT NOT NULL DEFAULT 'direct',             -- 'naukri', 'linkedin', 'direct', 'bulk_sourcing', 'referral'
    source_id TEXT REFERENCES candidate_sources(id) ON DELETE SET NULL,
    tags TEXT,                                         -- Comma-separated or JSON list of skills/tags
    notes TEXT,
    status TEXT NOT NULL DEFAULT 'active',             -- 'active', 'archived'
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 5. Applications linking candidate profiles to specific jobs
CREATE TABLE IF NOT EXISTS job_applications (
    id TEXT PRIMARY KEY NOT NULL,
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    candidate_profile_id TEXT NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    current_stage_id TEXT REFERENCES pipeline_stages(id) ON DELETE SET NULL,
    stage_position INTEGER NOT NULL DEFAULT 0,
    rating INTEGER,                                    -- 1 to 5 stars
    status TEXT NOT NULL DEFAULT 'active',             -- 'active', 'hired', 'rejected', 'withdrawn'
    applied_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    stage_entered_at DATETIME,
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 6. Resumes stored on disk and extracted text
CREATE TABLE IF NOT EXISTS candidate_resumes (
    id TEXT PRIMARY KEY NOT NULL,
    candidate_profile_id TEXT NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    file_name TEXT NOT NULL,
    file_path TEXT NOT NULL,
    file_size INTEGER,
    raw_text TEXT,
    parse_method TEXT NOT NULL DEFAULT 'digital',
    sha256 TEXT,
    has_local INTEGER NOT NULL DEFAULT 1,
    has_remote INTEGER NOT NULL DEFAULT 0,
    pending_upload INTEGER NOT NULL DEFAULT 0,
    remote_verified_at DATETIME,
    uploaded_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 7. Timestamped recruiter notes
CREATE TABLE IF NOT EXISTS candidate_notes (
    id TEXT PRIMARY KEY NOT NULL,
    candidate_profile_id TEXT NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    job_application_id TEXT REFERENCES job_applications(id) ON DELETE SET NULL,
    content TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 7b. Timestamped client account notes
CREATE TABLE IF NOT EXISTS client_notes (
    id TEXT PRIMARY KEY NOT NULL,
    client_id TEXT NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
    content TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 7c. Timestamped job requisition notes
CREATE TABLE IF NOT EXISTS job_notes (
    id TEXT PRIMARY KEY NOT NULL,
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    content TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 7d. Job requisition attachments stored on disk
CREATE TABLE IF NOT EXISTS job_attachments (
    id TEXT PRIMARY KEY NOT NULL,
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    file_name TEXT NOT NULL,
    file_path TEXT NOT NULL,
    file_size INTEGER,
    mime_type TEXT,
    sha256 TEXT,
    has_local INTEGER NOT NULL DEFAULT 1,
    has_remote INTEGER NOT NULL DEFAULT 0,
    pending_upload INTEGER NOT NULL DEFAULT 0,
    remote_verified_at DATETIME,
    uploaded_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 8. SQLite FTS5 Full-Text Search Virtual Table (candidate_profile_id stores TEXT UUIDv7)
CREATE VIRTUAL TABLE IF NOT EXISTS candidate_search_fts USING fts5(
    candidate_profile_id UNINDEXED,
    full_name,
    email,
    current_title,
    tags,
    resume_text,
    tokenize = 'porter unicode61'
);

-- Trigger to synchronize FTS index on hard candidate profile deletion
CREATE TRIGGER IF NOT EXISTS trg_candidate_profiles_delete AFTER DELETE ON candidate_profiles
BEGIN
    DELETE FROM candidate_search_fts WHERE candidate_profile_id = old.id;
END;

-- 9. Application settings key-value store (device-local; natural TEXT PK)
CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- 10. Custom recruiter-defined skill aliases for local taxonomy normalization (natural TEXT PK)
CREATE TABLE IF NOT EXISTS skill_aliases (
    surface_form TEXT PRIMARY KEY,
    canonical_name TEXT NOT NULL,
    category TEXT NOT NULL DEFAULT 'hard_skill',
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 11. Candidate sourcing channels (deterministic RFC 9562 UUIDv7 IDs for built-in defaults)
CREATE TABLE IF NOT EXISTS candidate_sources (
    id TEXT PRIMARY KEY NOT NULL,
    key TEXT NOT NULL,
    label TEXT NOT NULL,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

INSERT OR IGNORE INTO candidate_sources (id, key, label, is_default, created_at, updated_at) VALUES
    ('00000000-0000-7000-8000-000000000001', 'naukri', 'Naukri', 1, '2025-01-01T00:00:00.000000Z', '2025-01-01T00:00:00.000000Z'),
    ('00000000-0000-7000-8000-000000000002', 'linkedin', 'LinkedIn', 1, '2025-01-01T00:00:00.000000Z', '2025-01-01T00:00:00.000000Z'),
    ('00000000-0000-7000-8000-000000000003', 'direct', 'Direct', 1, '2025-01-01T00:00:00.000000Z', '2025-01-01T00:00:00.000000Z'),
    ('00000000-0000-7000-8000-000000000004', 'bulk_sourcing', 'Bulk Sourcing', 1, '2025-01-01T00:00:00.000000Z', '2025-01-01T00:00:00.000000Z'),
    ('00000000-0000-7000-8000-000000000005', 'resume_ingestion', 'CV Ingest', 1, '2025-01-01T00:00:00.000000Z', '2025-01-01T00:00:00.000000Z');

-- 12. Normalized candidate tags
CREATE TABLE IF NOT EXISTS tags (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE,
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS candidate_tags (
    candidate_profile_id TEXT NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (candidate_profile_id, tag_id)
);

-- 13. Calendar events (interviews, follow-ups, deadlines)
CREATE TABLE IF NOT EXISTS calendar_events (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    event_type TEXT NOT NULL DEFAULT 'interview', -- 'interview', 'follow_up', 'deadline', 'other'
    status TEXT NOT NULL DEFAULT 'scheduled',     -- 'unscheduled', 'scheduled', 'completed', 'cancelled'
    starts_at DATETIME,
    ends_at DATETIME,
    all_day INTEGER NOT NULL DEFAULT 0,
    location TEXT,
    description TEXT,
    candidate_profile_id TEXT REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    job_id TEXT REFERENCES jobs(id) ON DELETE CASCADE,
    job_application_id TEXT REFERENCES job_applications(id) ON DELETE SET NULL,
    client_id TEXT REFERENCES clients(id) ON DELETE CASCADE,
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 13b. Timestamped calendar event notes
CREATE TABLE IF NOT EXISTS event_notes (
    id TEXT PRIMARY KEY NOT NULL,
    calendar_event_id TEXT NOT NULL REFERENCES calendar_events(id) ON DELETE CASCADE,
    content TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);

-- 14. Quarantined sync conflicts (device-local)
CREATE TABLE IF NOT EXISTS sync_conflicts (
    table_name TEXT NOT NULL,
    record_id TEXT NOT NULL,
    reason TEXT NOT NULL,
    incoming_updated_at TEXT NOT NULL,
    existing_updated_at TEXT NOT NULL DEFAULT '',
    quarantined_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    direction TEXT NOT NULL DEFAULT 'push',
    change_json TEXT,
    retry_count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (table_name, record_id)
);

-- 15. Persisted origin device metadata for synced rows
CREATE TABLE IF NOT EXISTS sync_row_origins (
    table_name TEXT NOT NULL,
    row_id TEXT NOT NULL,
    origin_device_id TEXT NOT NULL,
    PRIMARY KEY (table_name, row_id)
);

-- [INDEXES]
-- Split out by db::Database::init_schema and applied via ensure_schema_indexes after column migrations.
CREATE UNIQUE INDEX IF NOT EXISTS idx_candidate_profiles_email_lower
    ON candidate_profiles (lower(email))
    WHERE email IS NOT NULL AND deleted_at IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_pipeline_stages_job_position_active
    ON pipeline_stages(job_id, position) WHERE deleted_at IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_job_applications_job_candidate_active
    ON job_applications(job_id, candidate_profile_id) WHERE deleted_at IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_candidate_sources_key_active
    ON candidate_sources(key) WHERE deleted_at IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_tags_name_nocase_active
    ON tags(name COLLATE NOCASE) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_job_attachments_job_id
    ON job_attachments(job_id);
CREATE INDEX IF NOT EXISTS idx_calendar_events_starts_at
    ON calendar_events(starts_at);
CREATE INDEX IF NOT EXISTS idx_calendar_events_candidate
    ON calendar_events(candidate_profile_id);
CREATE INDEX IF NOT EXISTS idx_calendar_events_job
    ON calendar_events(job_id);
CREATE INDEX IF NOT EXISTS idx_jobs_client_id
    ON jobs(client_id);
CREATE INDEX IF NOT EXISTS idx_jobs_status
    ON jobs(status);
CREATE INDEX IF NOT EXISTS idx_candidate_profiles_status_created_at
    ON candidate_profiles(status, created_at);
CREATE INDEX IF NOT EXISTS idx_candidate_profiles_source_status
    ON candidate_profiles(source, status);
CREATE INDEX IF NOT EXISTS idx_candidate_profiles_source_id
    ON candidate_profiles(source_id);
CREATE INDEX IF NOT EXISTS idx_job_applications_candidate_profile_id
    ON job_applications(candidate_profile_id);
CREATE INDEX IF NOT EXISTS idx_job_applications_current_stage_id
    ON job_applications(current_stage_id);
CREATE INDEX IF NOT EXISTS idx_candidate_resumes_candidate_uploaded
    ON candidate_resumes(candidate_profile_id, uploaded_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_candidate_notes_candidate_profile_id
    ON candidate_notes(candidate_profile_id);
CREATE INDEX IF NOT EXISTS idx_candidate_notes_job_application_id
    ON candidate_notes(job_application_id);
CREATE INDEX IF NOT EXISTS idx_client_notes_client_id
    ON client_notes(client_id);
CREATE INDEX IF NOT EXISTS idx_job_notes_job_id
    ON job_notes(job_id);
CREATE INDEX IF NOT EXISTS idx_event_notes_calendar_event_id
    ON event_notes(calendar_event_id);
CREATE INDEX IF NOT EXISTS idx_candidate_tags_tag_id
    ON candidate_tags(tag_id);
CREATE INDEX IF NOT EXISTS idx_calendar_events_job_application_id
    ON calendar_events(job_application_id);
CREATE INDEX IF NOT EXISTS idx_calendar_events_client_id
    ON calendar_events(client_id);

-- Sync cursor indexes (incremental pull: WHERE sync_seq > ?)
CREATE INDEX IF NOT EXISTS idx_clients_sync_seq
    ON clients(sync_seq);
CREATE INDEX IF NOT EXISTS idx_jobs_sync_seq
    ON jobs(sync_seq);
CREATE INDEX IF NOT EXISTS idx_pipeline_stages_sync_seq
    ON pipeline_stages(sync_seq);
CREATE INDEX IF NOT EXISTS idx_candidate_profiles_sync_seq
    ON candidate_profiles(sync_seq);
CREATE INDEX IF NOT EXISTS idx_job_applications_sync_seq
    ON job_applications(sync_seq);
CREATE INDEX IF NOT EXISTS idx_candidate_resumes_sync_seq
    ON candidate_resumes(sync_seq);
CREATE INDEX IF NOT EXISTS idx_candidate_notes_sync_seq
    ON candidate_notes(sync_seq);
CREATE INDEX IF NOT EXISTS idx_client_notes_sync_seq
    ON client_notes(sync_seq);
CREATE INDEX IF NOT EXISTS idx_job_notes_sync_seq
    ON job_notes(sync_seq);
CREATE INDEX IF NOT EXISTS idx_job_attachments_sync_seq
    ON job_attachments(sync_seq);
CREATE INDEX IF NOT EXISTS idx_skill_aliases_sync_seq
    ON skill_aliases(sync_seq);
CREATE INDEX IF NOT EXISTS idx_candidate_sources_sync_seq
    ON candidate_sources(sync_seq);
CREATE INDEX IF NOT EXISTS idx_tags_sync_seq
    ON tags(sync_seq);
CREATE INDEX IF NOT EXISTS idx_candidate_tags_sync_seq
    ON candidate_tags(sync_seq);
CREATE INDEX IF NOT EXISTS idx_calendar_events_sync_seq
    ON calendar_events(sync_seq);
CREATE INDEX IF NOT EXISTS idx_event_notes_sync_seq
    ON event_notes(sync_seq);

-- Unsynced local mutation indexes (partial: only rows awaiting push)
CREATE INDEX IF NOT EXISTS idx_clients_unsynced
    ON clients(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_jobs_unsynced
    ON jobs(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_pipeline_stages_unsynced
    ON pipeline_stages(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_candidate_profiles_unsynced
    ON candidate_profiles(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_job_applications_unsynced
    ON job_applications(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_candidate_resumes_unsynced
    ON candidate_resumes(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_candidate_notes_unsynced
    ON candidate_notes(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_client_notes_unsynced
    ON client_notes(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_job_notes_unsynced
    ON job_notes(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_job_attachments_unsynced
    ON job_attachments(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_skill_aliases_unsynced
    ON skill_aliases(surface_form) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_candidate_sources_unsynced
    ON candidate_sources(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_tags_unsynced
    ON tags(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_candidate_tags_unsynced
    ON candidate_tags(candidate_profile_id, tag_id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_calendar_events_unsynced
    ON calendar_events(id) WHERE sync_seq = 0;
CREATE INDEX IF NOT EXISTS idx_event_notes_unsynced
    ON event_notes(id) WHERE sync_seq = 0;

-- Soft-delete tombstone sweep indexes (partial: only tombstoned rows)
CREATE INDEX IF NOT EXISTS idx_clients_deleted_at
    ON clients(deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_jobs_deleted_at
    ON jobs(deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_candidate_profiles_deleted_at
    ON candidate_profiles(deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_job_applications_deleted_at
    ON job_applications(deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_candidate_resumes_deleted_at
    ON candidate_resumes(deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_job_attachments_deleted_at
    ON job_attachments(deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_calendar_events_deleted_at
    ON calendar_events(deleted_at) WHERE deleted_at IS NOT NULL;

-- Soft-delete active row indexes (partial: only live rows)
CREATE INDEX IF NOT EXISTS idx_pipeline_stages_active
    ON pipeline_stages(id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_candidate_notes_active
    ON candidate_notes(id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_client_notes_active
    ON client_notes(id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_job_notes_active
    ON job_notes(id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_skill_aliases_active
    ON skill_aliases(surface_form) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_candidate_sources_active
    ON candidate_sources(id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_tags_active
    ON tags(id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_candidate_tags_active
    ON candidate_tags(candidate_profile_id, tag_id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_event_notes_active
    ON event_notes(id) WHERE deleted_at IS NULL;

-- File storage upload queue indexes (partial: only active rows pending upload)
CREATE INDEX IF NOT EXISTS idx_candidate_resumes_pending_upload
    ON candidate_resumes(pending_upload) WHERE pending_upload = 1 AND deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_job_attachments_pending_upload
    ON job_attachments(pending_upload) WHERE pending_upload = 1 AND deleted_at IS NULL;

-- Pull conflict retry queue index (partial: only pull conflicts)
CREATE INDEX IF NOT EXISTS idx_sync_conflicts_pull_retry
    ON sync_conflicts(direction, reason, retry_count)
    WHERE direction = 'pull';
