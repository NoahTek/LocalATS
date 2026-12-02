import { invoke } from "@tauri-apps/api/core";

export type EmploymentType = "full_time" | "contract" | "part_time" | "internship";
export type JobStatus = "open" | "closed" | "draft";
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
  status?: JobStatus | null;
  description?: string | null;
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

export interface CandidateProfile {
  id: number;
  first_name: string;
  last_name: string;
  email: string | null;
  phone: string | null;
  linkedin_url: string | null;
  current_company: string | null;
  current_title: string | null;
  source: string;
  tags: string | null;
  notes: string | null;
  created_at: string;
  updated_at: string;
}

export interface CandidatePoolEntry extends CandidateProfile {
  cv_snippet: string | null;
  submission_count: number;
}

export interface NewCandidateProfile {
  first_name: string;
  last_name: string;
  email?: string | null;
  phone?: string | null;
  linkedin_url?: string | null;
  current_company?: string | null;
  current_title?: string | null;
  source?: string | null;
  tags?: string | null;
  notes?: string | null;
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
  created_at: string;
}

export interface CandidateResume {
  id: number;
  candidate_profile_id: number;
  file_name: string;
  file_path: string;
  file_size: number | null;
  raw_text: string | null;
  uploaded_at: string;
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
  tags: string;
  raw_text_len: number;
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
  tags: string | null;
  update_if_duplicate: boolean;
}

export interface CommitIngestResult {
  created: number;
  updated: number;
  skipped: number;
  submitted: number;
  ingested: IngestedResumeItem[];
  errors: string[];
}

export const api = {
  listClients: () => invoke<Client[]>("list_clients"),
  createClient: (client: NewClient) => invoke<Client>("create_client", { client }),
  listJobs: (clientId?: number | null) =>
    invoke<Job[]>("list_jobs", { clientId: clientId ?? null }),
  createJob: (job: NewJob) => invoke<Job>("create_job", { job }),
  getJobBoard: (jobId: number) => invoke<JobBoardData>("get_job_board", { jobId }),
  moveCandidateStage: (applicationId: number, targetStageId: number, newPosition = 0) =>
    invoke<void>("move_candidate_stage", { applicationId, targetStageId, newPosition }),
  submitCandidateToJob: (application: NewJobApplication) =>
    invoke<unknown>("submit_candidate_to_job", { application }),
  listCandidates: (sourceFilter?: string | null) =>
    invoke<CandidateProfile[]>("list_candidates", { sourceFilter: sourceFilter ?? null }),
  searchCandidates: (query: string, limit = 50) =>
    invoke<CandidateProfile[]>("search_candidates", { query, limit }),
  queryTalentPool: (query: string, sourceFilter?: string | null, limit = 200) =>
    invoke<CandidatePoolEntry[]>("query_talent_pool", {
      query,
      sourceFilter: sourceFilter ?? null,
      limit,
    }),
  createCandidate: (profile: NewCandidateProfile) =>
    invoke<CandidateProfile>("create_candidate", { profile }),
  updateCandidate: (candidateId: number, profile: UpdateCandidateProfile) =>
    invoke<CandidateProfile>("update_candidate", { candidateId, profile }),
  deleteCandidate: (candidateId: number) =>
    invoke<void>("delete_candidate", { candidateId }),
  updateApplicationRating: (applicationId: number, rating: number | null) =>
    invoke<void>("update_application_rating", { applicationId, rating }),
  updateApplicationStatus: (applicationId: number, status: string) =>
    invoke<void>("update_application_status", { applicationId, status }),
  getCandidateDetails: (candidateId: number) =>
    invoke<CandidateDetails | null>("get_candidate_details", { candidateId }),
  addNote: (candidateId: number, content: string, jobApplicationId?: number | null) =>
    invoke<CandidateNote>("add_note", {
      candidateId,
      jobApplicationId: jobApplicationId ?? null,
      content,
    }),
  updateNote: (noteId: number, content: string) =>
    invoke<CandidateNote>("update_note", { noteId, content }),
  deleteNote: (noteId: number) => invoke<void>("delete_note", { noteId }),
  ingestResumes: (paths: string[]) => invoke<IngestBatchResult>("ingest_resumes", { paths }),
  previewIngestResumes: (paths: string[]) =>
    invoke<PreviewIngestResult>("preview_ingest_resumes", { paths }),
  commitIngestResumes: (
    items: CommitResumeItem[],
    source?: string | null,
    jobId?: number | null
  ) =>
    invoke<CommitIngestResult>("commit_ingest_resumes", {
      items,
      source: source ?? null,
      jobId: jobId ?? null,
    }),
  openResumeExternal: (filePath: string) =>
    invoke<void>("open_resume_external", { filePath }),
};
