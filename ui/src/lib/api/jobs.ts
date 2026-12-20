import { apiFetch, apiJson, isTauri, tauriInvoke } from "./client.ts";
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

const INLINE_PREVIEW_EXTENSIONS = new Set([
  ".pdf",
  ".txt",
  ".md",
  ".png",
  ".jpg",
  ".jpeg",
  ".webp",
]);

function isInlinePreviewable(fileName: string): boolean {
  const lower = fileName.toLowerCase();
  const dot = lower.lastIndexOf(".");
  return dot !== -1 && INLINE_PREVIEW_EXTENSIONS.has(lower.slice(dot));
}

function triggerWebAttachmentDownload(
  attachment: Pick<JobAttachment, "id" | "file_name">
): void {
  const link = document.createElement("a");
  link.href = `/api/job-attachments/${attachment.id}/file`;
  link.download = attachment.file_name;
  document.body.appendChild(link);
  link.click();
  link.remove();
}

export const jobsApi = {
  listJobs: (clientId?: number | null) => {
    if (isTauri) {
      return tauriInvoke<Job[]>("list_jobs", { clientId: clientId ?? null });
    }
    const qs = clientId != null ? `?client_id=${encodeURIComponent(String(clientId))}` : "";
    return apiFetch<Job[]>(`/api/jobs${qs}`);
  },

  listArchivedJobs: (clientId?: number | null) => {
    if (isTauri) {
      return tauriInvoke<Job[]>("list_archived_jobs", { clientId: clientId ?? null });
    }
    const qs = clientId != null ? `?client_id=${encodeURIComponent(String(clientId))}` : "";
    return apiFetch<Job[]>(`/api/jobs/archived${qs}`);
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
      ? tauriInvoke<JobApplication>("submit_candidate_to_job", { application })
      : apiJson<JobApplication>("/api/applications", "POST", application),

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

  listJobAttachments: (jobId: number) =>
    isTauri
      ? tauriInvoke<JobAttachment[]>("list_job_attachments", { jobId })
      : apiFetch<JobAttachment[]>(`/api/jobs/${jobId}/attachments`),

  attachJobFile: (jobId: number, filePath: string) => {
    if (!isTauri) {
      return Promise.reject(
        new Error("Path-based job attachment is only available in the desktop app.")
      );
    }
    return tauriInvoke<JobAttachment>("attach_job_file", { jobId, filePath });
  },

  uploadJobAttachments: (jobId: number, files: File[]) => {
    const form = new FormData();
    for (const file of files) {
      form.append("file", file, file.name);
    }
    return apiFetch<JobAttachment[]>(`/api/jobs/${jobId}/attachments`, {
      method: "POST",
      body: form,
    });
  },

  deleteJobAttachment: (attachmentId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_job_attachment", { attachmentId })
      : apiFetch<void>(`/api/job-attachments/${attachmentId}`, { method: "DELETE" }),

  openJobAttachment: async (
    attachment: Pick<JobAttachment, "id" | "file_path" | "file_name">
  ) => {
    if (isTauri) {
      return tauriInvoke<void>("open_job_attachment_external", {
        filePath: attachment.file_path,
      });
    }
    if (isInlinePreviewable(attachment.file_name)) {
      window.open(
        `/api/job-attachments/${attachment.id}/file`,
        "_blank",
        "noopener,noreferrer"
      );
      return;
    }
    triggerWebAttachmentDownload(attachment);
  },

  downloadJobAttachment: async (
    attachment: Pick<JobAttachment, "id" | "file_path" | "file_name">
  ) => {
    if (isTauri) {
      return tauriInvoke<void>("open_job_attachment_external", {
        filePath: attachment.file_path,
      });
    }
    triggerWebAttachmentDownload(attachment);
  },
};
