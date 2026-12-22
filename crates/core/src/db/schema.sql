-- LocalATS Embedded SQLite Schema (WAL Mode + FTS5)

-- 1. Client companies the agency recruits for
CREATE TABLE IF NOT EXISTS clients (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    website TEXT,
    contact_name TEXT,
    contact_email TEXT,
    contact_phone TEXT,
    fee_percentage REAL,
    notes TEXT,
    default_pipeline_stages TEXT,
    status TEXT NOT NULL DEFAULT 'active', -- 'active', 'archived'
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 2. Job requisitions tied to a client
CREATE TABLE IF NOT EXISTS jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    client_id INTEGER NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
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
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 3. Pipeline stages per job
CREATE TABLE IF NOT EXISTS pipeline_stages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    position INTEGER NOT NULL,
    stage_type TEXT NOT NULL DEFAULT 'screening',      -- 'applied', 'screening', 'interview', 'shortlisted', 'offer', 'hired', 'rejected'
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(job_id, position)
);

-- 4. Global talent pool candidate bench
CREATE TABLE IF NOT EXISTS candidate_profiles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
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
    source_id INTEGER REFERENCES candidate_sources(id),
    tags TEXT,                                         -- Comma-separated or JSON list of skills/tags
    notes TEXT,
    status TEXT NOT NULL DEFAULT 'active',             -- 'active', 'archived'
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_candidate_profiles_email_lower
    ON candidate_profiles (lower(email))
    WHERE email IS NOT NULL;

-- 5. Applications linking candidate profiles to specific jobs
CREATE TABLE IF NOT EXISTS job_applications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    current_stage_id INTEGER REFERENCES pipeline_stages(id) ON DELETE SET NULL,
    stage_position INTEGER NOT NULL DEFAULT 0,
    rating INTEGER,                                    -- 1 to 5 stars
    status TEXT NOT NULL DEFAULT 'active',             -- 'active', 'hired', 'rejected', 'withdrawn'
    applied_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(job_id, candidate_profile_id)
);

-- 6. Resumes stored on disk and extracted text
CREATE TABLE IF NOT EXISTS candidate_resumes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    file_name TEXT NOT NULL,
    file_path TEXT NOT NULL,
    file_size INTEGER,
    raw_text TEXT,
    parse_method TEXT NOT NULL DEFAULT 'digital',
    uploaded_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 7. Timestamped recruiter notes
CREATE TABLE IF NOT EXISTS candidate_notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    job_application_id INTEGER REFERENCES job_applications(id) ON DELETE SET NULL,
    content TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 7b. Timestamped client account notes
CREATE TABLE IF NOT EXISTS client_notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    client_id INTEGER NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
    content TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 7c. Timestamped job requisition notes
CREATE TABLE IF NOT EXISTS job_notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    content TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 7d. Job requisition attachments stored on disk
CREATE TABLE IF NOT EXISTS job_attachments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    file_name TEXT NOT NULL,
    file_path TEXT NOT NULL,
    file_size INTEGER,
    mime_type TEXT,
    uploaded_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS idx_job_attachments_job_id ON job_attachments (job_id);

-- 8. SQLite FTS5 Full-Text Search Virtual Table
CREATE VIRTUAL TABLE IF NOT EXISTS candidate_search_fts USING fts5(
    candidate_profile_id UNINDEXED,
    full_name,
    email,
    current_title,
    tags,
    resume_text,
    tokenize = 'porter unicode61'
);

-- Trigger to synchronize FTS index on candidate profile deletion
CREATE TRIGGER IF NOT EXISTS trg_candidate_profiles_delete AFTER DELETE ON candidate_profiles
BEGIN
    DELETE FROM candidate_search_fts WHERE candidate_profile_id = old.id;
END;

-- 9. Application settings key-value store
CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- 10. Custom recruiter-defined skill aliases for local taxonomy normalization
CREATE TABLE IF NOT EXISTS skill_aliases (
    surface_form TEXT PRIMARY KEY,
    canonical_name TEXT NOT NULL,
    category TEXT NOT NULL DEFAULT 'hard_skill',
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 11. Candidate sourcing channels
CREATE TABLE IF NOT EXISTS candidate_sources (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    key TEXT NOT NULL UNIQUE,
    label TEXT NOT NULL,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

INSERT OR IGNORE INTO candidate_sources (key, label, is_default) VALUES
    ('naukri', 'Naukri', 1),
    ('linkedin', 'LinkedIn', 1),
    ('direct', 'Direct', 1),
    ('bulk_sourcing', 'Bulk Sourcing', 1),
    ('resume_ingestion', 'CV Ingest', 1);

-- 12. Normalized candidate tags
CREATE TABLE IF NOT EXISTS tags (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS candidate_tags (
    candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (candidate_profile_id, tag_id)
);

-- 13. Calendar events (interviews, follow-ups, deadlines)
CREATE TABLE IF NOT EXISTS calendar_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    event_type TEXT NOT NULL DEFAULT 'interview', -- 'interview', 'follow_up', 'deadline', 'other'
    status TEXT NOT NULL DEFAULT 'scheduled',     -- 'unscheduled', 'scheduled', 'completed', 'cancelled'
    starts_at DATETIME,
    ends_at DATETIME,
    all_day INTEGER NOT NULL DEFAULT 0,
    location TEXT,
    description TEXT,
    candidate_profile_id INTEGER REFERENCES candidate_profiles(id) ON DELETE CASCADE,
    job_id INTEGER REFERENCES jobs(id) ON DELETE CASCADE,
    job_application_id INTEGER REFERENCES job_applications(id) ON DELETE SET NULL,
    client_id INTEGER REFERENCES clients(id) ON DELETE CASCADE,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 13b. Timestamped calendar event notes
CREATE TABLE IF NOT EXISTS event_notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    calendar_event_id INTEGER NOT NULL REFERENCES calendar_events(id) ON DELETE CASCADE,
    content TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS idx_calendar_events_starts_at
    ON calendar_events(starts_at);
CREATE INDEX IF NOT EXISTS idx_calendar_events_candidate
    ON calendar_events(candidate_profile_id);
CREATE INDEX IF NOT EXISTS idx_calendar_events_job
    ON calendar_events(job_id);

-- [INDEXES] (split out by db::Database::init_schema and applied via ensure_schema_indexes after column migrations)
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
