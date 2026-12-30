import { api, type JobAttachment, type NewJob, type UpdateJob } from "../api";
import { formatError } from "../format";
import { omitKey } from "../store-types";
import { isCurrentRequest, nextRequestId, type AtsStoreContext } from "./context";

export async function refreshJobs(ctx: AtsStoreContext) {
  const reqId = nextRequestId(ctx, "jobs");
  const jobs = await api.listJobs(ctx.selectedClientId);
  if (!isCurrentRequest(ctx, "jobs", reqId)) return;
  ctx.jobs = jobs;
  const nextCache = { ...ctx.allJobsCache };
  for (const j of jobs) {
    nextCache[j.id] = j;
  }
  ctx.allJobsCache = nextCache;
  if (
    (ctx.selectedJobId === null || !jobs.some((j) => j.id === ctx.selectedJobId)) &&
    jobs.length > 0
  ) {
    ctx.selectedJobId = jobs[0].id;
  } else if (jobs.length === 0) {
    ctx.selectedJobId = null;
  }
  await ctx.refreshBoard();
}

export async function selectJob(ctx: AtsStoreContext, jobId: string) {
  ctx.selectedJobId = jobId;
  try {
    await ctx.refreshBoard();
  } catch (e) {
    ctx.showNotice("error", `Failed to load job board: ${formatError(e)}`);
  }
}

export async function jumpToBoard(
  ctx: AtsStoreContext,
  clientId: string,
  jobId: string,
  candidateId?: string,
  stageId?: string
) {
  ctx.selectedClientId = clientId;
  ctx.selectedJobId = jobId;
  ctx.pendingFocusCandidateId = candidateId ?? null;
  ctx.pendingFocusStageId = stageId ?? null;
  try {
    await ctx.refreshJobs();
    ctx.currentTab = "pipeline";
  } catch (e) {
    ctx.showNotice("error", `Failed to open pipeline board: ${formatError(e)}`);
  }
}

export async function refreshBoard(ctx: AtsStoreContext) {
  const reqId = nextRequestId(ctx, "board");
  const jobId = ctx.selectedJobId;
  if (jobId === null) {
    ctx.stages = [];
    ctx.boardCards = [];
    return;
  }
  const board = await api.getJobBoard(jobId);
  if (!isCurrentRequest(ctx, "board", reqId) || ctx.selectedJobId !== jobId) return;
  ctx.stages = board.stages;
  ctx.boardCards = board.cards;
  if (ctx.openJobIds.includes(jobId)) {
    ctx.jobBoardsCache = {
      ...ctx.jobBoardsCache,
      [jobId]: board,
    };
  }
}

export async function moveCardToStage(
  ctx: AtsStoreContext,
  applicationId: string,
  targetStageId: string,
  position = 0
) {
  await ctx.runAction("Failed to move candidate", async () => {
    await api.moveCandidateStage(applicationId, targetStageId, position);
    await ctx.refreshBoard();
    if (ctx.selectedCandidateId !== null) {
      await ctx.refreshCachedCandidate(ctx.selectedCandidateId);
    }
    if (ctx.inspectedJobId !== null && ctx.inspectedJobId !== ctx.selectedJobId) {
      await ctx.refreshCachedJob(ctx.inspectedJobId);
    }
  });
}

export async function submitCandidate(
  ctx: AtsStoreContext,
  candidateId: string,
  jobId: string,
  rating: number | null = null
) {
  await ctx.runAction(
    "Submission failed",
    async () => {
      await api.submitCandidateToJob({
        job_id: jobId,
        candidate_profile_id: candidateId,
        stage_position: 0,
        rating,
        status: "active",
      });
      ctx.submitModal = null;
      await Promise.all([
        ctx.refreshBoard(),
        ctx.refreshTalentPool(),
        ctx.refreshCachedCandidate(candidateId),
        ctx.refreshCachedJob(jobId),
      ]);
    },
    { successMessage: "Candidate submitted to requisition." }
  );
}

export async function submitCandidates(
  ctx: AtsStoreContext,
  candidateIds: string[],
  jobId: string,
  rating: number | null = null
) {
  await ctx.runAction("Failed to submit candidates", async () => {
    let submitted = 0;
    let failed = 0;
    let lastError: unknown = null;
    for (const candidateId of candidateIds) {
      try {
        await api.submitCandidateToJob({
          job_id: jobId,
          candidate_profile_id: candidateId,
          stage_position: 0,
          rating,
          status: "active",
        });
        submitted += 1;
      } catch (e) {
        failed += 1;
        lastError = e;
      }
    }
    ctx.submitModal = null;
    await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool(), ctx.refreshCachedJob(jobId)]);
    if (failed === 0) {
      ctx.showNotice(
        "success",
        `Submitted ${submitted} candidate${submitted === 1 ? "" : "s"} to requisition.`
      );
    } else if (submitted > 0) {
      ctx.showNotice(
        "info",
        `Submitted ${submitted} candidate(s); ${failed} skipped or failed (${formatError(lastError)}).`
      );
    } else {
      ctx.showNotice(
        "error",
        lastError
          ? `Failed to submit selected candidates: ${formatError(lastError)}`
          : "Failed to submit selected candidates."
      );
    }
  });
}

export async function deleteSubmission(
  ctx: AtsStoreContext,
  applicationId: string,
  candidateId: string,
  jobId: string
) {
  await ctx.runAction(
    "Failed to remove submission",
    async () => {
      await api.deleteJobApplication(applicationId);
      await Promise.all([
        ctx.refreshBoard(),
        ctx.refreshTalentPool(),
        ctx.refreshCachedCandidate(candidateId),
        ctx.refreshCachedJob(jobId),
      ]);
    },
    { successMessage: "Submission removed." }
  );
}

export async function updateApplicationRating(
  ctx: AtsStoreContext,
  applicationId: string,
  rating: number | null
) {
  await ctx.runAction("Failed to update rating", async () => {
    await api.updateApplicationRating(applicationId, rating);
    await ctx.refreshBoard();
    if (ctx.selectedCandidateId !== null) {
      await ctx.refreshCachedCandidate(ctx.selectedCandidateId);
    }
  });
}

export async function updateApplicationStatus(
  ctx: AtsStoreContext,
  applicationId: string,
  status: string
) {
  await ctx.runAction(
    "Failed to update status",
    async () => {
      await api.updateApplicationStatus(applicationId, status);
      await ctx.refreshBoard();
      if (ctx.selectedCandidateId !== null) {
        await ctx.refreshCachedCandidate(ctx.selectedCandidateId);
      }
    },
    { successMessage: `Submission marked as ${status}.` }
  );
}

async function refreshOpenClientJobs(ctx: AtsStoreContext, clientId: string) {
  if (!ctx.openClientIds.includes(clientId)) return;
  const reqId = nextRequestId(ctx, `client-jobs:${clientId}`);
  const clientJobs = await api.listJobs(clientId);
  if (
    !isCurrentRequest(ctx, `client-jobs:${clientId}`, reqId) ||
    !ctx.openClientIds.includes(clientId)
  ) {
    return;
  }
  ctx.clientJobsCache = { ...ctx.clientJobsCache, [clientId]: clientJobs };
}

async function refreshOpenJobNotes(ctx: AtsStoreContext, jobId: string) {
  if (!ctx.openJobIds.includes(jobId)) return;
  const reqId = nextRequestId(ctx, `job-notes:${jobId}`);
  const notes = await api.listJobNotes(jobId);
  if (
    !isCurrentRequest(ctx, `job-notes:${jobId}`, reqId) ||
    !ctx.openJobIds.includes(jobId)
  ) {
    return;
  }
  ctx.jobNotesCache = { ...ctx.jobNotesCache, [jobId]: notes };
}

export async function createJob(ctx: AtsStoreContext, payload: NewJob) {
  return ctx.runAction(
    "Failed to create requisition",
    async () => {
      const job = await api.createJob(payload);
      if (ctx.selectedClientId !== null && ctx.selectedClientId !== job.client_id) {
        ctx.selectedClientId = job.client_id;
      }
      await ctx.refreshJobs();
      await ctx.selectJob(job.id);
      await refreshOpenClientJobs(ctx, job.client_id);
      await ctx.openJobTab(job.id, { focus: true });
      return job;
    },
    { successMessage: (j) => `Requisition "${j.title}" created.`, rethrow: true }
  );
}

export async function updateJob(ctx: AtsStoreContext, jobId: string, payload: UpdateJob) {
  return ctx.runAction(
    "Failed to update requisition",
    async () => {
      const job = await api.updateJob(jobId, payload);
      ctx.allJobsCache = { ...ctx.allJobsCache, [job.id]: job };
      await ctx.refreshJobs();
      await refreshOpenClientJobs(ctx, job.client_id);
      if (ctx.selectedCandidateId !== null) {
        await ctx.refreshCachedCandidate(ctx.selectedCandidateId);
      }
      return job;
    },
    { successMessage: (j) => `Requisition "${j.title}" updated.`, rethrow: true }
  );
}

export async function archiveJob(ctx: AtsStoreContext, jobId: string) {
  const job = ctx.allJobsCache[jobId] ?? ctx.jobs.find((j) => j.id === jobId);
  if (!job) return;
  await ctx.runAction(
    "Failed to archive requisition",
    async () => {
      await api.updateJob(jobId, {
        client_id: job.client_id,
        title: job.title,
        department: job.department,
        location: job.location,
        employment_type: job.employment_type,
        salary_min: job.salary_min,
        salary_max: job.salary_max,
        currency: job.currency,
        fee_percentage: job.fee_percentage,
        status: "archived",
        description: job.description,
      });
      ctx.closeJobTab(jobId);
      if (ctx.selectedJobId === jobId) ctx.selectedJobId = null;
      ctx.allJobsCache = omitKey(ctx.allJobsCache, jobId);
      await ctx.refreshJobs();
      await refreshOpenClientJobs(ctx, job.client_id);
      if (ctx.selectedCandidateId !== null) {
        await ctx.refreshCachedCandidate(ctx.selectedCandidateId);
      }
    },
    { successMessage: `Archived "${job.title}".` }
  );
}

export async function deleteJob(ctx: AtsStoreContext, jobId: string) {
  const target = ctx.allJobsCache[jobId] ?? ctx.jobs.find((j) => j.id === jobId);
  const targetTitle = target?.title;
  await ctx.runAction(
    "Failed to delete requisition",
    async () => {
      await api.deleteJob(jobId);
      ctx.closeJobTab(jobId);
      if (ctx.selectedJobId === jobId) ctx.selectedJobId = null;
      ctx.allJobsCache = omitKey(ctx.allJobsCache, jobId);
      await Promise.all([ctx.refreshJobs(), ctx.refreshTalentPool()]);
      if (target) {
        await refreshOpenClientJobs(ctx, target.client_id);
      }
      if (ctx.selectedCandidateId !== null) {
        await ctx.refreshCachedCandidate(ctx.selectedCandidateId);
      }
    },
    {
      successMessage: targetTitle ? `Requisition "${targetTitle}" deleted.` : "Requisition deleted.",
    }
  );
}

export async function addJobNote(
  ctx: AtsStoreContext,
  jobId: string,
  content: string,
  pinned = false
) {
  await ctx.runAction(
    "Failed to save job note",
    async () => {
      await api.addJobNote(jobId, content, pinned);
      await refreshOpenJobNotes(ctx, jobId);
    },
    { successMessage: "Job note saved." }
  );
}

export async function updateJobNote(
  ctx: AtsStoreContext,
  jobId: string,
  noteId: string,
  content: string,
  pinned = false
) {
  await ctx.runAction(
    "Failed to update job note",
    async () => {
      await api.updateJobNote(noteId, content, pinned);
      await refreshOpenJobNotes(ctx, jobId);
    },
    { successMessage: "Job note updated." }
  );
}

export async function deleteJobNote(ctx: AtsStoreContext, jobId: string, noteId: string) {
  await ctx.runAction(
    "Failed to delete job note",
    async () => {
      await api.deleteJobNote(noteId);
      await refreshOpenJobNotes(ctx, jobId);
    },
    { successMessage: "Job note deleted." }
  );
}

export async function refreshJobAttachments(ctx: AtsStoreContext, jobId: string) {
  if (!ctx.openJobIds.includes(jobId)) return;
  const reqId = nextRequestId(ctx, `job-attachments:${jobId}`);
  const attachments = await api.listJobAttachments(jobId);
  if (
    !isCurrentRequest(ctx, `job-attachments:${jobId}`, reqId) ||
    !ctx.openJobIds.includes(jobId)
  ) {
    return;
  }
  ctx.jobAttachmentsCache = { ...ctx.jobAttachmentsCache, [jobId]: attachments };
}

export async function attachJobFilePaths(
  ctx: AtsStoreContext,
  jobId: string,
  paths: string[]
) {
  if (paths.length === 0) return;
  await ctx.runAction(
    "Failed to attach file",
    async () => {
      let attached = 0;
      try {
        for (const filePath of paths) {
          await api.attachJobFile(jobId, filePath);
          attached += 1;
        }
      } finally {
        if (attached > 0) {
          await refreshJobAttachments(ctx, jobId);
        }
      }
      return attached;
    },
    {
      successMessage: (count) =>
        `Attached ${count} file${count === 1 ? "" : "s"} to requisition.`,
    }
  );
}

export async function uploadJobAttachmentFiles(
  ctx: AtsStoreContext,
  jobId: string,
  files: File[]
) {
  if (files.length === 0) return;
  await ctx.runAction(
    "Failed to upload attachment",
    async () => {
      try {
        const uploaded = await api.uploadJobAttachments(jobId, files);
        return uploaded.length;
      } finally {
        await refreshJobAttachments(ctx, jobId);
      }
    },
    {
      successMessage: (count) =>
        `Uploaded ${count} file${count === 1 ? "" : "s"} to requisition.`,
    }
  );
}

export async function deleteJobAttachment(
  ctx: AtsStoreContext,
  jobId: string,
  attachmentId: string
) {
  await ctx.runAction(
    "Failed to delete attachment",
    async () => {
      await api.deleteJobAttachment(attachmentId);
      await refreshJobAttachments(ctx, jobId);
    },
    { successMessage: "Attachment deleted." }
  );
}

export async function openJobAttachment(
  ctx: AtsStoreContext,
  attachment: Pick<JobAttachment, "id" | "file_path" | "file_name">
) {
  await ctx.runAction("Failed to open attachment", () => api.openJobAttachment(attachment));
}

export async function downloadJobAttachment(
  ctx: AtsStoreContext,
  attachment: Pick<JobAttachment, "id" | "file_path" | "file_name">
) {
  await ctx.runAction("Failed to download attachment", () =>
    api.downloadJobAttachment(attachment)
  );
}
