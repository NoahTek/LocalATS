import { apiFetch, apiFetchBlob, apiJson, isTauri, tauriInvoke, toResumeFormData } from "./client.ts";
import { fetchAndOpenOrDownload } from "../download.ts";
import type {
  CandidateDetails,
  CandidateResume,
  CommitIngestResult,
  CommitResumeItem,
  PreviewIngestResult,
  ResumePreviewItem,
} from "./types.ts";

const RESUME_OCR_TIMEOUT_MS = 180_000;

export const resumesApi = {
  previewIngestResumes: (paths: string[]) => {
    if (!isTauri) {
      return Promise.reject(
        new Error("Path-based resume preview is only available in the desktop app.")
      );
    }
    return tauriInvoke<PreviewIngestResult>("preview_ingest_resumes", { paths });
  },

  previewIngestResumeFiles: (files: File[]) => {
    if (isTauri) {
      return Promise.reject(
        new Error("Multipart resume upload is only available in the web server app.")
      );
    }
    return apiFetch<PreviewIngestResult>(
      "/api/resumes/preview",
      {
        method: "POST",
        body: toResumeFormData(files),
      },
      true,
      RESUME_OCR_TIMEOUT_MS
    );
  },

  commitIngestResumes: (
    items: CommitResumeItem[],
    source?: string | null,
    jobId?: string | null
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
      return tauriInvoke<void>("open_resume_external", { resumeId: resume.id });
    }
    return fetchAndOpenOrDownload(
      () => apiFetchBlob(`/api/resumes/${encodeURIComponent(resume.id)}/file`),
      resume.file_name,
      resume.file_name.toLowerCase().endsWith(".pdf")
    );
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
      : apiJson<ResumePreviewItem>(
          "/api/resumes/reparse",
          "POST",
          {
            staged_path: stagedPath,
            file_name: fileName,
            ocr_engine: ocrEngine,
          },
          RESUME_OCR_TIMEOUT_MS
        ),

  reparseCandidateResume: (candidateId: string, resumeId: string, ocrEngine: string) =>
    isTauri
      ? tauriInvoke<CandidateDetails>("reparse_candidate_resume", {
          candidateId,
          resumeId,
          ocrEngine,
        })
      : apiJson<CandidateDetails>(
          `/api/candidates/${encodeURIComponent(candidateId)}/resumes/${encodeURIComponent(resumeId)}/reparse`,
          "POST",
          { ocr_engine: ocrEngine },
          RESUME_OCR_TIMEOUT_MS
        ),

  updateCandidateResumeText: (candidateId: string, resumeId: string, rawText: string) =>
    isTauri
      ? tauriInvoke<CandidateDetails>("update_candidate_resume_text", {
          candidateId,
          resumeId,
          rawText,
        })
      : apiJson<CandidateDetails>(
          `/api/candidates/${encodeURIComponent(candidateId)}/resumes/${encodeURIComponent(resumeId)}`,
          "PUT",
          { raw_text: rawText }
        ),
};
