import { apiFetch, apiFetchBlob, apiJson, isTauri, tauriInvoke } from "./client.ts";
import { fetchAndOpenOrDownload } from "../download.ts";
import { isInlinePreviewable } from "../utils/jobAttachments.ts";
import type {
  Job,
  JobApplication,
  JobAttachment,
  JobBoardData,
  JobNote,
  NewJob,
  NewJobApplication,
  OverviewData,
  PipelineStage,
  UpdateJob,
  UpdateJobPipeline,
} from "./types.ts";

export const jobsApi = {
  listJobs: (clientId?: string | null) => {
    if (isTauri) {
      return tauriInvoke<Job[]>("list_jobs", { clientId: clientId ?? null });
    }
    const qs = clientId != null ? `?client_id=${encodeURIComponent(clientId)}` : "";
    return apiFetch<Job[]>(`/api/jobs${qs}`);
  },

  listArchivedJobs: (clientId?: string | null) => {
    if (isTauri) {
      return tauriInvoke<Job[]>("list_archived_jobs", { clientId: clientId ?? null });
    }
    const qs = clientId != null ? `?client_id=${encodeURIComponent(clientId)}` : "";
    return apiFetch<Job[]>(`/api/jobs/archived${qs}`);
  },

  createJob: (job: NewJob) =>
    isTauri ? tauriInvoke<Job>("create_job", { job }) : apiJson<Job>("/api/jobs", "POST", job),

  updateJob: (jobId: string, job: UpdateJob) =>
    isTauri
      ? tauriInvoke<Job>("update_job", { jobId, job })
      : apiJson<Job>(`/api/jobs/${encodeURIComponent(jobId)}`, "PUT", job),

  deleteJob: (jobId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_job", { jobId })
      : apiFetch<void>(`/api/jobs/${encodeURIComponent(jobId)}`, { method: "DELETE" }),

  getJobBoard: (jobId: string) =>
    isTauri
      ? tauriInvoke<JobBoardData>("get_job_board", { jobId })
      : apiFetch<JobBoardData>(`/api/jobs/${encodeURIComponent(jobId)}/board`),

  getOverviewData: () =>
    isTauri
      ? tauriInvoke<OverviewData>("get_overview_data")
      : apiFetch<OverviewData>("/api/overview"),

  updateJobPipeline: (jobId: string, payload: UpdateJobPipeline) =>
    isTauri
      ? tauriInvoke<PipelineStage[]>("update_job_pipeline", { jobId, payload })
      : apiJson<PipelineStage[]>(`/api/jobs/${encodeURIComponent(jobId)}/pipeline`, "PUT", payload),

  moveCandidateStage: (applicationId: string, targetStageId: string, newPosition = 0) =>
    isTauri
      ? tauriInvoke<void>("move_candidate_stage", { applicationId, targetStageId, newPosition })
      : apiJson<void>(`/api/applications/${encodeURIComponent(applicationId)}/move`, "POST", {
          target_stage_id: targetStageId,
          new_position: newPosition,
        }),

  submitCandidateToJob: (application: NewJobApplication) =>
    isTauri
      ? tauriInvoke<JobApplication>("submit_candidate_to_job", { application })
      : apiJson<JobApplication>("/api/applications", "POST", application),

  listJobNotes: (jobId: string) =>
    isTauri
      ? tauriInvoke<JobNote[]>("list_job_notes", { jobId })
      : apiFetch<JobNote[]>(`/api/jobs/${encodeURIComponent(jobId)}/notes`),

  addJobNote: (jobId: string, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<JobNote>("add_job_note", { jobId, content, pinned })
      : apiJson<JobNote>(`/api/jobs/${encodeURIComponent(jobId)}/notes`, "POST", { content, pinned }),

  updateJobNote: (noteId: string, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<JobNote>("update_job_note", { noteId, content, pinned })
      : apiJson<JobNote>(`/api/job-notes/${encodeURIComponent(noteId)}`, "PATCH", { content, pinned }),

  deleteJobNote: (noteId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_job_note", { noteId })
      : apiFetch<void>(`/api/job-notes/${encodeURIComponent(noteId)}`, { method: "DELETE" }),

  listJobAttachments: (jobId: string) =>
    isTauri
      ? tauriInvoke<JobAttachment[]>("list_job_attachments", { jobId })
      : apiFetch<JobAttachment[]>(`/api/jobs/${encodeURIComponent(jobId)}/attachments`),

  attachJobFile: (jobId: string, filePath: string) => {
    if (!isTauri) {
      return Promise.reject(
        new Error("Path-based job attachment is only available in the desktop app.")
      );
    }
    return tauriInvoke<JobAttachment>("attach_job_file", { jobId, filePath });
  },

  uploadJobAttachments: (jobId: string, files: File[]) => {
    if (isTauri) {
      return Promise.reject(
        new Error("File upload is only available in the web server app.")
      );
    }
    const form = new FormData();
    for (const file of files) {
      form.append("file", file, file.name);
    }
    return apiFetch<JobAttachment[]>(`/api/jobs/${encodeURIComponent(jobId)}/attachments`, {
      method: "POST",
      body: form,
    });
  },

  deleteJobAttachment: (attachmentId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_job_attachment", { attachmentId })
      : apiFetch<void>(`/api/job-attachments/${encodeURIComponent(attachmentId)}`, { method: "DELETE" }),

  openJobAttachment: async (
    attachment: Pick<JobAttachment, "id" | "file_path" | "file_name">
  ) => {
    if (isTauri) {
      return tauriInvoke<void>("open_job_attachment_external", {
        attachmentId: attachment.id,
      });
    }
    return fetchAndOpenOrDownload(
      () => apiFetchBlob(`/api/job-attachments/${encodeURIComponent(attachment.id)}/file`),
      attachment.file_name,
      isInlinePreviewable(attachment.file_name)
    );
  },

  downloadJobAttachment: async (
    attachment: Pick<JobAttachment, "id" | "file_path" | "file_name">
  ) => {
    if (isTauri) {
      return tauriInvoke<void>("open_job_attachment_external", {
        attachmentId: attachment.id,
      });
    }
    return fetchAndOpenOrDownload(
      () => apiFetchBlob(`/api/job-attachments/${encodeURIComponent(attachment.id)}/file`),
      attachment.file_name,
      false
    );
  },
};
