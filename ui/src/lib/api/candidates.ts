import { apiFetch, apiJson, isTauri, tauriInvoke } from "./client.ts";
import type {
  CandidateDetails,
  CandidateNote,
  CandidatePoolEntry,
  CandidateProfile,
  CandidateSource,
  NewCandidateProfile,
  TagRecord,
  UpdateCandidateProfile,
} from "./types.ts";

export const candidatesApi = {
  queryTalentPool: (
    query: string,
    sourceFilter?: string | null,
    limit = 200,
    statusFilter?: string | null,
    tagFilter?: string | null
  ) => {
    if (isTauri) {
      return tauriInvoke<CandidatePoolEntry[]>("query_talent_pool", {
        query,
        sourceFilter: sourceFilter ?? null,
        limit,
        statusFilter: statusFilter ?? null,
        tagFilter: tagFilter ?? null,
      });
    }
    const params = new URLSearchParams({ q: query, limit: String(limit) });
    if (sourceFilter) params.set("source", sourceFilter);
    if (statusFilter) params.set("status", statusFilter);
    if (tagFilter) params.set("tag", tagFilter);
    return apiFetch<CandidatePoolEntry[]>(`/api/talent-pool?${params.toString()}`);
  },

  createCandidate: (profile: NewCandidateProfile) =>
    isTauri
      ? tauriInvoke<CandidateProfile>("create_candidate", { profile })
      : apiJson<CandidateProfile>("/api/candidates", "POST", profile),

  updateCandidate: (candidateId: string, profile: UpdateCandidateProfile) =>
    isTauri
      ? tauriInvoke<CandidateProfile>("update_candidate", { candidateId, profile })
      : apiJson<CandidateProfile>(`/api/candidates/${encodeURIComponent(candidateId)}`, "PUT", profile),

  deleteCandidate: (candidateId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_candidate", { candidateId })
      : apiFetch<void>(`/api/candidates/${encodeURIComponent(candidateId)}`, { method: "DELETE" }),

  updateApplicationRating: (applicationId: string, rating: number | null) =>
    isTauri
      ? tauriInvoke<void>("update_application_rating", { applicationId, rating })
      : apiJson<void>(`/api/applications/${encodeURIComponent(applicationId)}/rating`, "PATCH", { rating }),

  updateApplicationStatus: (applicationId: string, status: string) =>
    isTauri
      ? tauriInvoke<void>("update_application_status", { applicationId, status })
      : apiJson<void>(`/api/applications/${encodeURIComponent(applicationId)}/status`, "PATCH", { status }),

  deleteJobApplication: (applicationId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_job_application", { applicationId })
      : apiFetch<void>(`/api/applications/${encodeURIComponent(applicationId)}`, { method: "DELETE" }),

  deleteCandidateResume: (resumeId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_candidate_resume", { resumeId })
      : apiFetch<void>(`/api/resumes/${encodeURIComponent(resumeId)}`, { method: "DELETE" }),

  listSources: () =>
    isTauri
      ? tauriInvoke<CandidateSource[]>("list_sources")
      : apiFetch<CandidateSource[]>("/api/sources"),

  createSource: (label: string) =>
    isTauri
      ? tauriInvoke<CandidateSource>("create_source", { label })
      : apiJson<CandidateSource>("/api/sources", "POST", { label }),

  updateSource: (sourceId: string, label: string) =>
    isTauri
      ? tauriInvoke<CandidateSource>("update_source", { sourceId, label })
      : apiJson<CandidateSource>(`/api/sources/${encodeURIComponent(sourceId)}`, "PATCH", { label }),

  deleteSource: (sourceId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_source", { sourceId })
      : apiFetch<void>(`/api/sources/${encodeURIComponent(sourceId)}`, { method: "DELETE" }),

  listTags: () =>
    isTauri
      ? tauriInvoke<TagRecord[]>("list_tags")
      : apiFetch<TagRecord[]>("/api/tags"),

  createTag: (name: string) =>
    isTauri
      ? tauriInvoke<TagRecord>("create_tag", { name })
      : apiJson<TagRecord>("/api/tags", "POST", { name }),

  updateTag: (tagId: string, name: string) =>
    isTauri
      ? tauriInvoke<TagRecord>("update_tag", { tagId, name })
      : apiJson<TagRecord>(`/api/tags/${encodeURIComponent(tagId)}`, "PATCH", { name }),

  deleteTag: (tagId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_tag", { tagId })
      : apiFetch<void>(`/api/tags/${encodeURIComponent(tagId)}`, { method: "DELETE" }),

  getCandidateDetails: (candidateId: string) =>
    isTauri
      ? tauriInvoke<CandidateDetails | null>("get_candidate_details", { candidateId })
      : apiFetch<CandidateDetails | null>(`/api/candidates/${encodeURIComponent(candidateId)}`),

  addNote: (
    candidateId: string,
    content: string,
    jobApplicationId?: string | null,
    pinned = false,
  ) =>
    isTauri
      ? tauriInvoke<CandidateNote>("add_note", {
          candidateId,
          jobApplicationId: jobApplicationId ?? null,
          content,
          pinned,
        })
      : apiJson<CandidateNote>(`/api/candidates/${encodeURIComponent(candidateId)}/notes`, "POST", {
          job_application_id: jobApplicationId ?? null,
          content,
          pinned,
        }),

  updateNote: (
    noteId: string,
    content: string,
    jobApplicationId?: string | null,
    pinned = false,
  ) =>
    isTauri
      ? tauriInvoke<CandidateNote>("update_note", {
          noteId,
          content,
          jobApplicationId: jobApplicationId ?? null,
          pinned,
        })
      : apiJson<CandidateNote>(`/api/notes/${encodeURIComponent(noteId)}`, "PATCH", {
          content,
          job_application_id: jobApplicationId ?? null,
          pinned,
        }),

  deleteNote: (noteId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_note", { noteId })
      : apiFetch<void>(`/api/notes/${encodeURIComponent(noteId)}`, { method: "DELETE" }),
};
