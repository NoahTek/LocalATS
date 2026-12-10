export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function tauriInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

const AUTH_TOKEN_STORAGE_KEY = "localats.authToken";

function getStoredAuthToken(): string | null {
  if (typeof localStorage === "undefined") return null;
  const val = localStorage.getItem(AUTH_TOKEN_STORAGE_KEY)?.trim();
  return val ? val : null;
}

function setStoredAuthToken(token: string | null) {
  if (typeof localStorage === "undefined") return;
  if (token && token.trim()) {
    localStorage.setItem(AUTH_TOKEN_STORAGE_KEY, token.trim());
  } else {
    localStorage.removeItem(AUTH_TOKEN_STORAGE_KEY);
  }
}

async function apiFetch<T>(path: string, init?: RequestInit, allowAuthPrompt = true): Promise<T> {
  const headers = new Headers(init?.headers);
  const token = getStoredAuthToken();
  if (token && !headers.has("Authorization")) {
    headers.set("Authorization", `Bearer ${token}`);
  }

  const res = await fetch(path, { ...init, headers });
  if (res.status === 401 && allowAuthPrompt && typeof window !== "undefined") {
    const entered = window.prompt("LocalATS requires an access token (LOCALATS_TOKEN):");
    if (entered && entered.trim()) {
      setStoredAuthToken(entered);
      return apiFetch<T>(path, init, false);
    }
    setStoredAuthToken(null);
  }

  if (!res.ok) {
    const text = await res.text();
    let msg = text || `Request failed (${res.status})`;
    try {
      const parsed = JSON.parse(text) as { error?: string };
      if (parsed?.error) msg = parsed.error;
    } catch {
      // keep raw text
    }
    throw new Error(msg);
  }
  if (res.status === 204) {
    return undefined as T;
  }
  const text = await res.text();
  if (!text) {
    return undefined as T;
  }
  return JSON.parse(text) as T;
}

function apiJson<T>(path: string, method: string, body?: unknown): Promise<T> {
  return apiFetch<T>(path, {
    method,
    headers: { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
}

function toResumeFormData(files: File[]): FormData {
  const form = new FormData();
  for (const file of files) {
    form.append("files", file, file.name);
  }
  return form;
}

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

export const api = {
  listClients: () =>
    isTauri ? tauriInvoke<Client[]>("list_clients") : apiFetch<Client[]>("/api/clients"),

  listArchivedClients: () =>
    isTauri
      ? tauriInvoke<Client[]>("list_archived_clients")
      : apiFetch<Client[]>("/api/clients/archived"),

  createClient: (client: NewClient) =>
    isTauri
      ? tauriInvoke<Client>("create_client", { client })
      : apiJson<Client>("/api/clients", "POST", client),

  updateClient: (clientId: number, client: UpdateClient) =>
    isTauri
      ? tauriInvoke<Client>("update_client", { clientId, client })
      : apiJson<Client>(`/api/clients/${clientId}`, "PUT", client),

  deleteClient: (clientId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_client", { clientId })
      : apiFetch<void>(`/api/clients/${clientId}`, { method: "DELETE" }),

  listJobs: (clientId?: number | null) => {
    if (isTauri) {
      return tauriInvoke<Job[]>("list_jobs", { clientId: clientId ?? null });
    }
    const qs = clientId != null ? `?client_id=${encodeURIComponent(String(clientId))}` : "";
    return apiFetch<Job[]>(`/api/jobs${qs}`);
  },

  createJob: (job: NewJob) =>
    isTauri ? tauriInvoke<Job>("create_job", { job }) : apiJson<Job>("/api/jobs", "POST", job),

  updateJob: (jobId: number, job: UpdateJob) =>
    isTauri
      ? tauriInvoke<Job>("update_job", { jobId, job })
      : apiJson<Job>(`/api/jobs/${jobId}`, "PUT", job),

  deleteJob: (jobId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_job", { jobId })
      : apiFetch<void>(`/api/jobs/${jobId}`, { method: "DELETE" }),

  getJobBoard: (jobId: number) =>
    isTauri
      ? tauriInvoke<JobBoardData>("get_job_board", { jobId })
      : apiFetch<JobBoardData>(`/api/jobs/${jobId}/board`),

  getOverviewData: () =>
    isTauri
      ? tauriInvoke<OverviewData>("get_overview_data")
      : apiFetch<OverviewData>("/api/overview"),

  updateJobPipeline: (jobId: number, payload: UpdateJobPipeline) =>
    isTauri
      ? tauriInvoke<PipelineStage[]>("update_job_pipeline", { jobId, payload })
      : apiJson<PipelineStage[]>(`/api/jobs/${jobId}/pipeline`, "PUT", payload),

  moveCandidateStage: (applicationId: number, targetStageId: number, newPosition = 0) =>
    isTauri
      ? tauriInvoke<void>("move_candidate_stage", { applicationId, targetStageId, newPosition })
      : apiJson<void>(`/api/applications/${applicationId}/move`, "POST", {
          target_stage_id: targetStageId,
          new_position: newPosition,
        }),

  submitCandidateToJob: (application: NewJobApplication) =>
    isTauri
      ? tauriInvoke<unknown>("submit_candidate_to_job", { application })
      : apiJson<unknown>("/api/applications", "POST", application),

  listCandidates: (sourceFilter?: string | null) => {
    if (isTauri) {
      return tauriInvoke<CandidateProfile[]>("list_candidates", {
        sourceFilter: sourceFilter ?? null,
      });
    }
    const qs = sourceFilter ? `?source=${encodeURIComponent(sourceFilter)}` : "";
    return apiFetch<CandidateProfile[]>(`/api/candidates${qs}`);
  },

  searchCandidates: (query: string, limit = 50) => {
    if (isTauri) {
      return tauriInvoke<CandidateProfile[]>("search_candidates", { query, limit });
    }
    const params = new URLSearchParams({ q: query, limit: String(limit) });
    return apiFetch<CandidateProfile[]>(`/api/candidates/search?${params.toString()}`);
  },

  queryTalentPool: (query: string, sourceFilter?: string | null, limit = 200) => {
    if (isTauri) {
      return tauriInvoke<CandidatePoolEntry[]>("query_talent_pool", {
        query,
        sourceFilter: sourceFilter ?? null,
        limit,
      });
    }
    const params = new URLSearchParams({ q: query, limit: String(limit) });
    if (sourceFilter) params.set("source", sourceFilter);
    return apiFetch<CandidatePoolEntry[]>(`/api/talent-pool?${params.toString()}`);
  },

  createCandidate: (profile: NewCandidateProfile) =>
    isTauri
      ? tauriInvoke<CandidateProfile>("create_candidate", { profile })
      : apiJson<CandidateProfile>("/api/candidates", "POST", profile),

  updateCandidate: (candidateId: number, profile: UpdateCandidateProfile) =>
    isTauri
      ? tauriInvoke<CandidateProfile>("update_candidate", { candidateId, profile })
      : apiJson<CandidateProfile>(`/api/candidates/${candidateId}`, "PUT", profile),

  deleteCandidate: (candidateId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_candidate", { candidateId })
      : apiFetch<void>(`/api/candidates/${candidateId}`, { method: "DELETE" }),

  retagAllCandidates: () =>
    isTauri
      ? tauriInvoke<number>("retag_all_candidates")
      : apiJson<{ updated: number }>("/api/candidates/retag", "POST").then((r) => r.updated),

  updateApplicationRating: (applicationId: number, rating: number | null) =>
    isTauri
      ? tauriInvoke<void>("update_application_rating", { applicationId, rating })
      : apiJson<void>(`/api/applications/${applicationId}/rating`, "PATCH", { rating }),

  updateApplicationStatus: (applicationId: number, status: string) =>
    isTauri
      ? tauriInvoke<void>("update_application_status", { applicationId, status })
      : apiJson<void>(`/api/applications/${applicationId}/status`, "PATCH", { status }),

  deleteJobApplication: (applicationId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_job_application", { applicationId })
      : apiFetch<void>(`/api/applications/${applicationId}`, { method: "DELETE" }),

  deleteCandidateResume: (resumeId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_candidate_resume", { resumeId })
      : apiFetch<void>(`/api/resumes/${resumeId}`, { method: "DELETE" }),

  listSources: () =>
    isTauri
      ? tauriInvoke<CandidateSource[]>("list_sources")
      : apiFetch<CandidateSource[]>("/api/sources"),

  createSource: (label: string) =>
    isTauri
      ? tauriInvoke<CandidateSource>("create_source", { label })
      : apiJson<CandidateSource>("/api/sources", "POST", { label }),

  updateSource: (sourceId: number, label: string) =>
    isTauri
      ? tauriInvoke<CandidateSource>("update_source", { sourceId, label })
      : apiJson<CandidateSource>(`/api/sources/${sourceId}`, "PATCH", { label }),

  deleteSource: (sourceId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_source", { sourceId })
      : apiFetch<void>(`/api/sources/${sourceId}`, { method: "DELETE" }),

  listTags: () =>
    isTauri
      ? tauriInvoke<TagRecord[]>("list_tags")
      : apiFetch<TagRecord[]>("/api/tags"),

  createTag: (name: string) =>
    isTauri
      ? tauriInvoke<TagRecord>("create_tag", { name })
      : apiJson<TagRecord>("/api/tags", "POST", { name }),

  updateTag: (tagId: number, name: string) =>
    isTauri
      ? tauriInvoke<TagRecord>("update_tag", { tagId, name })
      : apiJson<TagRecord>(`/api/tags/${tagId}`, "PATCH", { name }),

  deleteTag: (tagId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_tag", { tagId })
      : apiFetch<void>(`/api/tags/${tagId}`, { method: "DELETE" }),

  getCandidateDetails: (candidateId: number) =>
    isTauri
      ? tauriInvoke<CandidateDetails | null>("get_candidate_details", { candidateId })
      : apiFetch<CandidateDetails | null>(`/api/candidates/${candidateId}`),

  addNote: (
    candidateId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned = false,
  ) =>
    isTauri
      ? tauriInvoke<CandidateNote>("add_note", {
          candidateId,
          jobApplicationId: jobApplicationId ?? null,
          content,
          pinned,
        })
      : apiJson<CandidateNote>(`/api/candidates/${candidateId}/notes`, "POST", {
          job_application_id: jobApplicationId ?? null,
          content,
          pinned,
        }),

  updateNote: (
    noteId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned = false,
  ) =>
    isTauri
      ? tauriInvoke<CandidateNote>("update_note", {
          noteId,
          content,
          jobApplicationId: jobApplicationId ?? null,
          pinned,
        })
      : apiJson<CandidateNote>(`/api/notes/${noteId}`, "PATCH", {
          content,
          job_application_id: jobApplicationId ?? null,
          pinned,
        }),

  deleteNote: (noteId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_note", { noteId })
      : apiFetch<void>(`/api/notes/${noteId}`, { method: "DELETE" }),

  listClientNotes: (clientId: number) =>
    isTauri
      ? tauriInvoke<ClientNote[]>("list_client_notes", { clientId })
      : apiFetch<ClientNote[]>(`/api/clients/${clientId}/notes`),

  addClientNote: (clientId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<ClientNote>("add_client_note", { clientId, content, pinned })
      : apiJson<ClientNote>(`/api/clients/${clientId}/notes`, "POST", { content, pinned }),

  updateClientNote: (noteId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<ClientNote>("update_client_note", { noteId, content, pinned })
      : apiJson<ClientNote>(`/api/client-notes/${noteId}`, "PATCH", { content, pinned }),

  deleteClientNote: (noteId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_client_note", { noteId })
      : apiFetch<void>(`/api/client-notes/${noteId}`, { method: "DELETE" }),

  listJobNotes: (jobId: number) =>
    isTauri
      ? tauriInvoke<JobNote[]>("list_job_notes", { jobId })
      : apiFetch<JobNote[]>(`/api/jobs/${jobId}/notes`),

  addJobNote: (jobId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<JobNote>("add_job_note", { jobId, content, pinned })
      : apiJson<JobNote>(`/api/jobs/${jobId}/notes`, "POST", { content, pinned }),

  updateJobNote: (noteId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<JobNote>("update_job_note", { noteId, content, pinned })
      : apiJson<JobNote>(`/api/job-notes/${noteId}`, "PATCH", { content, pinned }),

  deleteJobNote: (noteId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_job_note", { noteId })
      : apiFetch<void>(`/api/job-notes/${noteId}`, { method: "DELETE" }),

  ingestResumes: (paths: string[]) =>
    tauriInvoke<IngestBatchResult>("ingest_resumes", { paths }),

  ingestResumeFiles: (files: File[]) =>
    apiFetch<IngestBatchResult>("/api/resumes/ingest", {
      method: "POST",
      body: toResumeFormData(files),
    }),

  previewIngestResumes: (paths: string[]) =>
    tauriInvoke<PreviewIngestResult>("preview_ingest_resumes", { paths }),

  previewIngestResumeFiles: (files: File[]) =>
    apiFetch<PreviewIngestResult>("/api/resumes/preview", {
      method: "POST",
      body: toResumeFormData(files),
    }),

  commitIngestResumes: (
    items: CommitResumeItem[],
    source?: string | null,
    jobId?: number | null
  ) =>
    isTauri
      ? tauriInvoke<CommitIngestResult>("commit_ingest_resumes", {
          items,
          source: source ?? null,
          jobId: jobId ?? null,
        })
      : apiJson<CommitIngestResult>("/api/resumes/commit", "POST", {
          items,
          source: source ?? null,
          job_id: jobId ?? null,
        }),

  openResumeExternal: async (
    resume: Pick<CandidateResume, "id" | "file_path" | "file_name">
  ) => {
    if (isTauri) {
      return tauriInvoke<void>("open_resume_external", { filePath: resume.file_path });
    }
    const url = `/api/resumes/${resume.id}/file`;
    if (resume.file_name.toLowerCase().endsWith(".pdf")) {
      window.open(url, "_blank", "noopener,noreferrer");
      return;
    }
    const link = document.createElement("a");
    link.href = url;
    link.download = resume.file_name;
    document.body.appendChild(link);
    link.click();
    link.remove();
  },

  getOcrEngine: async (): Promise<string> => {
    if (isTauri) {
      return tauriInvoke<string>("get_ocr_engine");
    }
    const res = await apiFetch<{ engine: string }>("/api/settings/ocr");
    return res.engine;
  },

  setOcrEngine: async (engine: string): Promise<string> => {
    if (isTauri) {
      return tauriInvoke<string>("set_ocr_engine", { engine });
    }
    const res = await apiJson<{ engine: string }>("/api/settings/ocr", "PUT", { engine });
    return res.engine;
  },

  reparseStagedResume: (stagedPath: string, fileName: string, ocrEngine: string) =>
    isTauri
      ? tauriInvoke<ResumePreviewItem>("reparse_staged_resume", {
          stagedPath,
          fileName,
          ocrEngine,
        })
      : apiJson<ResumePreviewItem>("/api/resumes/reparse", "POST", {
          staged_path: stagedPath,
          file_name: fileName,
          ocr_engine: ocrEngine,
        }),

  reparseCandidateResume: (candidateId: number, resumeId: number, ocrEngine: string) =>
    isTauri
      ? tauriInvoke<CandidateDetails>("reparse_candidate_resume", {
          candidateId,
          resumeId,
          ocrEngine,
        })
      : apiJson<CandidateDetails>(
          `/api/candidates/${candidateId}/resumes/${resumeId}/reparse`,
          "POST",
          { ocr_engine: ocrEngine }
        ),

  listCalendarEvents: (filter?: CalendarEventFilter) => {
    if (isTauri) {
      return tauriInvoke<CalendarEventItem[]>("list_calendar_events", {
        filter: filter ?? null,
      });
    }
    const params = new URLSearchParams();
    if (filter?.start) params.set("start", filter.start);
    if (filter?.end) params.set("end", filter.end);
    if (filter?.event_type) params.set("event_type", filter.event_type);
    if (filter?.status) params.set("status", filter.status);
    if (filter?.candidate_profile_id != null) {
      params.set("candidate_profile_id", String(filter.candidate_profile_id));
    }
    if (filter?.job_id != null) params.set("job_id", String(filter.job_id));
    if (filter?.client_id != null) params.set("client_id", String(filter.client_id));
    const qs = params.toString();
    return apiFetch<CalendarEventItem[]>(`/api/calendar-events${qs ? `?${qs}` : ""}`);
  },

  createCalendarEvent: (event: NewCalendarEvent) =>
    isTauri
      ? tauriInvoke<CalendarEventItem>("create_calendar_event", { event })
      : apiJson<CalendarEventItem>("/api/calendar-events", "POST", event),

  updateCalendarEvent: (eventId: number, patch: UpdateCalendarEvent) =>
    isTauri
      ? tauriInvoke<CalendarEventItem>("update_calendar_event", { eventId, patch })
      : apiJson<CalendarEventItem>(`/api/calendar-events/${eventId}`, "PATCH", patch),

  deleteCalendarEvent: (eventId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_calendar_event", { eventId })
      : apiFetch<void>(`/api/calendar-events/${eventId}`, { method: "DELETE" }),

  listEventNotes: (eventId: number) =>
    isTauri
      ? tauriInvoke<EventNote[]>("list_event_notes", { eventId })
      : apiFetch<EventNote[]>(`/api/calendar-events/${eventId}/notes`),

  addEventNote: (eventId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<EventNote>("add_event_note", { eventId, content, pinned })
      : apiJson<EventNote>(`/api/calendar-events/${eventId}/notes`, "POST", { content, pinned }),

  updateEventNote: (noteId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<EventNote>("update_event_note", { noteId, content, pinned })
      : apiJson<EventNote>(`/api/event-notes/${noteId}`, "PATCH", { content, pinned }),

  deleteEventNote: (noteId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_event_note", { noteId })
      : apiFetch<void>(`/api/event-notes/${noteId}`, { method: "DELETE" }),

  checkForUpdates: async (currentVersion: string): Promise<UpdateCheckResult> => {
    const res = await fetch(
      "https://api.github.com/repos/NoahTek/LocalATS/releases/latest",
      { headers: { Accept: "application/vnd.github+json" } }
    );
    if (res.status === 404) {
      return {
        status: "no_releases",
        currentVersion,
        latestVersion: null,
        releaseUrl: "https://github.com/NoahTek/LocalATS/releases",
      };
    }
    if (!res.ok) {
      throw new Error(`GitHub API returned ${res.status}`);
    }
    const data = (await res.json()) as {
      tag_name?: string;
      html_url?: string;
    };
    const latestRaw = (data.tag_name ?? "").replace(/^v/i, "").trim();
    const currentClean = currentVersion.replace(/^v/i, "").trim();
    const hasUpdate = latestRaw.length > 0 && compareSemver(latestRaw, currentClean) > 0;
    return {
      status: hasUpdate ? "update_available" : "up_to_date",
      currentVersion: currentClean,
      latestVersion: latestRaw || null,
      releaseUrl: data.html_url ?? "https://github.com/NoahTek/LocalATS/releases",
    };
  },
};

export interface UpdateCheckResult {
  status: "up_to_date" | "update_available" | "no_releases";
  currentVersion: string;
  latestVersion: string | null;
  releaseUrl: string;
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

function compareSemver(a: string, b: string): number {
  const pa = a.split(".").map((n) => parseInt(n, 10) || 0);
  const pb = b.split(".").map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}
