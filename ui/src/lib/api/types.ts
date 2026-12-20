export type EmploymentType = "full_time" | "contract" | "part_time" | "internship";
export type JobStatus = "open" | "closed" | "draft" | "archived";
export type StageType =
  | "applied"
  | "screening"
  | "interview"
  | "shortlisted"
  | "offer"
  | "hired"
  | "rejected";

export interface Client {
  id: number;
  name: string;
  website: string | null;
  contact_name: string | null;
  contact_email: string | null;
  contact_phone: string | null;
  fee_percentage: number | null;
  notes: string | null;
  default_pipeline_stages?: PipelineStageTemplate[] | null;
  status: string;
  created_at: string;
  updated_at: string;
}

export interface NewClient {
  name: string;
  website?: string | null;
  contact_name?: string | null;
  contact_email?: string | null;
  contact_phone?: string | null;
  fee_percentage?: number | null;
  notes?: string | null;
}

export interface UpdateClient extends NewClient {
  status?: string | null;
}

export interface Job {
  id: number;
  client_id: number;
  title: string;
  department: string | null;
  location: string | null;
  employment_type: EmploymentType;
  salary_min: number | null;
  salary_max: number | null;
  currency: string;
  fee_percentage: number | null;
  status: JobStatus;
  description: string | null;
  created_at: string;
  updated_at: string;
}

export interface NewJob {
  client_id: number;
  title: string;
  department?: string | null;
  location?: string | null;
  employment_type?: EmploymentType | null;
  salary_min?: number | null;
  salary_max?: number | null;
  currency?: string | null;
  fee_percentage?: number | null;
  save_fee_as_client_default?: boolean | null;
  status?: JobStatus | null;
  description?: string | null;
  pipeline_stages?: PipelineStageTemplate[] | null;
  save_as_client_default?: boolean | null;
}

export interface UpdateJob {
  client_id?: number | null;
  title: string;
  department?: string | null;
  location?: string | null;
  employment_type?: EmploymentType | null;
  salary_min?: number | null;
  salary_max?: number | null;
  currency?: string | null;
  fee_percentage?: number | null;
  save_fee_as_client_default?: boolean | null;
  status?: JobStatus | null;
  description?: string | null;
  pipeline_stages?: PipelineStageTemplate[] | null;
  save_as_client_default?: boolean | null;
}

export interface PipelineStage {
  id: number;
  job_id: number;
  name: string;
  position: number;
  stage_type: StageType;
  created_at: string;
  updated_at: string;
}

export interface PipelineStageTemplate {
  name: string;
  stage_type: StageType;
}

export interface UpdatePipelineStageInput {
  id?: number | null;
  name: string;
  stage_type: StageType;
}

export interface StageDeleteMigration {
  stage_id: number;
  move_to_stage_id?: number | null;
}

export interface UpdateJobPipeline {
  stages: UpdatePipelineStageInput[];
  delete_stage_migrations?: StageDeleteMigration[];
  save_as_client_default?: boolean;
}

export interface EducationEntry {
  level: string;
  specialization: string | null;
  institution: string | null;
  graduation_year: number | null;
  rank: number;
  canonical: string;
}

export interface ExperienceEntry {
  title: string | null;
  company: string | null;
  start_date: string | null;
  end_date: string | null;
  is_current: boolean;
}

export interface AuditFlag {
  code: string;
  field: string;
  severity: "warning" | "info";
  message: string;
}

export interface CandidateProfile {
  id: number;
  first_name: string;
  last_name: string;
  email: string | null;
  phone: string | null;
  linkedin_url: string | null;
  current_company: string | null;
  current_title: string | null;
  location?: string | null;
  highest_education?: string | null;
  educations_json?: string | null;
  total_experience_years?: number | null;
  experiences_json?: string | null;
  additional_links_json?: string | null;
  certifications_json?: string | null;
  languages_json?: string | null;
  source: string;
  tags: string | null;
  notes: string | null;
  status: string;
  created_at: string;
  updated_at: string;
}

export interface CandidatePoolEntry extends CandidateProfile {
  cv_snippet: string | null;
  submission_count: number;
}

export interface CandidateSource {
  id: number;
  key: string;
  label: string;
  is_default: boolean;
  created_at: string;
}

export interface TagRecord {
  id: number;
  name: string;
  candidate_count: number;
  created_at: string;
}

export interface NewCandidateProfile {
  first_name: string;
  last_name: string;
  email?: string | null;
  phone?: string | null;
  linkedin_url?: string | null;
  current_company?: string | null;
  current_title?: string | null;
  location?: string | null;
  highest_education?: string | null;
  educations_json?: string | null;
  total_experience_years?: number | null;
  experiences_json?: string | null;
  additional_links_json?: string | null;
  certifications_json?: string | null;
  languages_json?: string | null;
  source?: string | null;
  tags?: string | null;
  notes?: string | null;
  status?: string | null;
}

export type UpdateCandidateProfile = NewCandidateProfile;

export interface CandidateBoardCard {
  application_id: number;
  candidate_profile_id: number;
  full_name: string;
  email: string | null;
  phone: string | null;
  current_company: string | null;
  current_title: string | null;
  tags: string | null;
  rating: number | null;
  stage_id: number;
  stage_position: number;
  applied_at: string;
  days_in_stage: number;
  notes: CandidateNote[];
}

export interface SubmissionDetail {
  application_id: number;
  job_id: number;
  job_title: string;
  client_id: number;
  client_name: string;
  stage_id: number | null;
  stage_name: string | null;
  stage_type: string | null;
  status: string;
  rating: number | null;
  applied_at: string;
}

export interface CandidateNote {
  id: number;
  candidate_profile_id: number;
  job_application_id: number | null;
  content: string;
  pinned: boolean;
  created_at: string;
}

export interface ClientNote {
  id: number;
  client_id: number;
  content: string;
  pinned?: boolean;
  created_at: string;
}

export interface JobNote {
  id: number;
  job_id: number;
  content: string;
  pinned?: boolean;
  created_at: string;
}

export interface JobAttachment {
  id: number;
  job_id: number;
  file_name: string;
  file_path: string;
  file_size: number | null;
  mime_type: string | null;
  uploaded_at: string;
}

export interface CandidateResume {
  id: number;
  candidate_profile_id: number;
  file_name: string;
  file_path: string;
  file_size: number | null;
  raw_text: string | null;
  parse_method?: string;
  uploaded_at: string;
}

export interface JobApplication {
  id: number;
  job_id: number;
  candidate_profile_id: number;
  current_stage_id: number | null;
  stage_position: number;
  rating: number | null;
  status: string;
  applied_at: string;
  updated_at: string;
}

export interface NewJobApplication {
  job_id: number;
  candidate_profile_id: number;
  current_stage_id?: number | null;
  stage_position?: number | null;
  rating?: number | null;
  status?: string | null;
}

export interface JobBoardData {
  stages: PipelineStage[];
  cards: CandidateBoardCard[];
}

export interface OverviewData {
  jobs: Job[];
  boards: Record<number, JobBoardData>;
}

export interface CandidateDetails {
  profile: CandidateProfile;
  submissions: SubmissionDetail[];
  notes: CandidateNote[];
  resumes: CandidateResume[];
}

export interface IngestedResumeItem {
  profile: CandidateProfile;
  resume: CandidateResume;
}

export interface IngestBatchResult {
  ingested: IngestedResumeItem[];
  errors: string[];
}

export interface ResumePreviewItem {
  id: string;
  staged_path: string;
  file_name: string;
  first_name: string;
  last_name: string;
  email: string | null;
  phone: string | null;
  linkedin_url: string | null;
  current_title: string | null;
  current_company: string | null;
  location?: string | null;
  highest_education?: string | null;
  educations?: EducationEntry[];
  experiences?: ExperienceEntry[];
  total_experience_years?: number | null;
  additional_links?: string[];
  certifications?: string[];
  languages?: string[];
  audit_flags?: AuditFlag[];
  tags: string;
  raw_text: string;
  raw_text_len: number;
  parse_method: string;
  status: "ready" | "duplicate" | "missing_email" | "error";
  duplicate_candidate_id: number | null;
  error_message: string | null;
}

export interface PreviewIngestResult {
  items: ResumePreviewItem[];
  errors: string[];
}

export interface CommitResumeItem {
  staged_path: string;
  file_name: string;
  first_name: string;
  last_name: string;
  email: string | null;
  phone: string | null;
  linkedin_url: string | null;
  current_title: string | null;
  current_company: string | null;
  location?: string | null;
  highest_education?: string | null;
  educations?: EducationEntry[];
  experiences?: ExperienceEntry[];
  total_experience_years?: number | null;
  additional_links?: string[];
  certifications?: string[];
  languages?: string[];
  tags: string | null;
  update_if_duplicate: boolean;
  raw_text?: string | null;
  parse_method?: string | null;
}

export interface CommitIngestResult {
  created: number;
  updated: number;
  skipped: number;
  submitted: number;
  ingested: IngestedResumeItem[];
  errors: string[];
}

export interface UpdateCheckResult {
  status: "up_to_date" | "update_available" | "no_releases";
  currentVersion: string;
  latestVersion: string | null;
  releaseUrl: string;
  canAutoInstall: boolean;
  notes: string | null;
}

export interface UpdateProgress {
  phase: "downloading" | "installing";
  downloadedBytes: number;
  totalBytes: number | null;
}

export type CalendarEventType = "interview" | "follow_up" | "deadline" | "other";
export type CalendarEventStatus = "scheduled" | "completed" | "cancelled";

export interface CalendarEventItem {
  id: number;
  title: string;
  event_type: CalendarEventType;
  status: CalendarEventStatus;
  starts_at: string;
  ends_at: string | null;
  all_day: boolean;
  location: string | null;
  description: string | null;
  candidate_profile_id: number | null;
  candidate_name: string | null;
  job_id: number | null;
  job_title: string | null;
  job_application_id: number | null;
  client_id: number | null;
  client_name: string | null;
  created_at: string;
  updated_at: string;
}

export interface NewCalendarEvent {
  title: string;
  event_type?: CalendarEventType;
  status?: CalendarEventStatus;
  starts_at: string;
  ends_at?: string | null;
  all_day?: boolean;
  location?: string | null;
  description?: string | null;
  candidate_profile_id?: number | null;
  job_id?: number | null;
  job_application_id?: number | null;
  client_id?: number | null;
}

export interface UpdateCalendarEvent {
  title?: string;
  event_type?: CalendarEventType;
  status?: CalendarEventStatus;
  starts_at?: string;
  ends_at?: string | null;
  all_day?: boolean;
  location?: string | null;
  description?: string | null;
  candidate_profile_id?: number | null;
  job_id?: number | null;
  job_application_id?: number | null;
  client_id?: number | null;
}

export interface CalendarEventFilter {
  start?: string;
  end?: string;
  event_type?: CalendarEventType;
  status?: CalendarEventStatus;
  candidate_profile_id?: number;
  job_id?: number;
  client_id?: number;
}

export interface EventNote {
  id: number;
  calendar_event_id: number;
  content: string;
  pinned?: boolean;
  created_at: string;
}
