import { apiFetch, apiJson, isTauri, tauriInvoke } from "./client";
import type {
  CandidateDetails,
  CandidateNote,
  CandidatePoolEntry,
  CandidateProfile,
  CandidateSource,
  NewCandidateProfile,
  TagRecord,
  UpdateCandidateProfile,
} from "./types";

export const candidatesApi = {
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

  queryTalentPool: (
    query: string,
    sourceFilter?: string | null,
    limit = 200,
    statusFilter?: string | null
  ) => {
    if (isTauri) {
      return tauriInvoke<CandidatePoolEntry[]>("query_talent_pool", {
        query,
        sourceFilter: sourceFilter ?? null,
        limit,
        statusFilter: statusFilter ?? null,
      });
    }
    const params = new URLSearchParams({ q: query, limit: String(limit) });
    if (sourceFilter) params.set("source", sourceFilter);
    if (statusFilter) params.set("status", statusFilter);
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
};
