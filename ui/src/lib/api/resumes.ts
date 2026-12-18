import { apiFetch, apiJson, isTauri, tauriInvoke, toResumeFormData } from "./client";
import type {
  CandidateDetails,
  CandidateResume,
  CommitIngestResult,
  CommitResumeItem,
  IngestBatchResult,
  PreviewIngestResult,
  ResumePreviewItem,
} from "./types";

export const resumesApi = {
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

  updateCandidateResumeText: (candidateId: number, resumeId: number, rawText: string) =>
    isTauri
      ? tauriInvoke<CandidateDetails>("update_candidate_resume_text", {
          candidateId,
          resumeId,
          rawText,
        })
      : apiJson<CandidateDetails>(
          `/api/candidates/${candidateId}/resumes/${resumeId}`,
          "PUT",
          { raw_text: rawText }
        ),
};
