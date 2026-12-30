import { api, type NewCandidateProfile, type UpdateCandidateProfile } from "../api";
import { formatError } from "../format";
import {
  isCurrentRequest,
  nextRequestId,
  TALENT_POOL_LIMIT,
  toUpdateCandidateProfile,
  type AtsStoreContext,
} from "./context";

export async function refreshTalentPool(ctx: AtsStoreContext) {
  const reqId = nextRequestId(ctx, "talentPool");
  const result = await api.queryTalentPool(
    ctx.searchQuery,
    ctx.sourceFilter,
    TALENT_POOL_LIMIT,
    ctx.talentStatusFilter,
    ctx.tagFilter
  );
  if (!isCurrentRequest(ctx, "talentPool", reqId)) return;
  ctx.talentPool = result;
}

export async function setTalentStatusFilter(
  ctx: AtsStoreContext,
  status: "active" | "archived"
) {
  ctx.talentStatusFilter = status;
  try {
    await ctx.refreshTalentPool();
  } catch (e) {
    ctx.showNotice("error", `Failed to filter candidates by status: ${formatError(e)}`);
  }
}

export async function refreshSources(ctx: AtsStoreContext) {
  ctx.sources = await api.listSources();
}

export async function createSource(ctx: AtsStoreContext, label: string) {
  return ctx.runAction(
    "Failed to add source",
    async () => {
      const created = await api.createSource(label);
      await ctx.refreshSources();
      return created;
    },
    { successMessage: (c) => `Added source "${c.label}".` }
  );
}

export async function updateSource(ctx: AtsStoreContext, sourceId: string, label: string) {
  return ctx.runAction(
    "Failed to update source",
    async () => {
      const updated = await api.updateSource(sourceId, label);
      await Promise.all([ctx.refreshSources(), ctx.refreshTalentPool()]);
      return updated;
    },
    { successMessage: (u) => `Updated source to "${u.label}".` }
  );
}

export async function deleteSource(ctx: AtsStoreContext, sourceId: string) {
  await ctx.runAction(
    "Failed to delete source",
    async () => {
      await api.deleteSource(sourceId);
      await Promise.all([ctx.refreshSources(), ctx.refreshTalentPool()]);
    },
    { successMessage: "Source deleted (candidates reassigned to Direct)." }
  );
}

export async function refreshTags(ctx: AtsStoreContext) {
  ctx.tags = await api.listTags();
}

export async function createTag(ctx: AtsStoreContext, name: string) {
  return ctx.runAction(
    "Failed to add tag",
    async () => {
      const created = await api.createTag(name);
      await ctx.refreshTags();
      return created;
    },
    { successMessage: (c) => `Added tag "${c.name}".` }
  );
}

export async function updateTag(ctx: AtsStoreContext, tagId: string, name: string) {
  return ctx.runAction(
    "Failed to rename tag",
    async () => {
      const updated = await api.updateTag(tagId, name);
      await Promise.all([ctx.refreshTags(), ctx.refreshTalentPool(), ctx.refreshBoard()]);
      return updated;
    },
    { successMessage: (u) => `Renamed tag to "${u.name}".` }
  );
}

export async function deleteTag(ctx: AtsStoreContext, tagId: string) {
  await ctx.runAction(
    "Failed to delete tag",
    async () => {
      await api.deleteTag(tagId);
      await Promise.all([ctx.refreshTags(), ctx.refreshTalentPool(), ctx.refreshBoard()]);
    },
    { successMessage: "Tag deleted from all candidates." }
  );
}

export async function setSourceFilter(ctx: AtsStoreContext, source: string | null) {
  ctx.sourceFilter = source;
  try {
    await ctx.refreshTalentPool();
  } catch (e) {
    ctx.showNotice("error", `Failed to filter candidates by source: ${formatError(e)}`);
  }
}

export async function setTagFilter(ctx: AtsStoreContext, tag: string | null) {
  ctx.tagFilter = tag;
  try {
    await ctx.refreshTalentPool();
  } catch (e) {
    ctx.showNotice("error", `Failed to filter candidates by tag: ${formatError(e)}`);
  }
}

export async function deleteResume(ctx: AtsStoreContext, resumeId: string, candidateId: string) {
  await ctx.runAction(
    "Failed to delete CV",
    async () => {
      await api.deleteCandidateResume(resumeId);
      await Promise.all([ctx.refreshTalentPool(), ctx.refreshCachedCandidate(candidateId)]);
    },
    { successMessage: "CV deleted." }
  );
}

async function refreshAfterCandidateNote(ctx: AtsStoreContext, candidateId: string) {
  await ctx.refreshCachedCandidate(candidateId);
  if (ctx.selectedJobId != null) {
    await ctx.refreshBoard();
  }
}

export async function addQuickNote(
  ctx: AtsStoreContext,
  candidateId: string,
  content: string,
  jobApplicationId?: string | null,
  pinned = false
) {
  await ctx.runAction(
    "Failed to save note",
    async () => {
      await api.addNote(candidateId, content, jobApplicationId ?? null, pinned);
      await refreshAfterCandidateNote(ctx, candidateId);
    },
    { successMessage: "Note saved." }
  );
}

export async function updateNote(
  ctx: AtsStoreContext,
  candidateId: string,
  noteId: string,
  content: string,
  jobApplicationId?: string | null,
  pinned = false
) {
  await ctx.runAction(
    "Failed to update note",
    async () => {
      await api.updateNote(noteId, content, jobApplicationId ?? null, pinned);
      await refreshAfterCandidateNote(ctx, candidateId);
    },
    { successMessage: "Note updated." }
  );
}

export async function deleteNote(ctx: AtsStoreContext, candidateId: string, noteId: string) {
  await ctx.runAction(
    "Failed to delete note",
    async () => {
      await api.deleteNote(noteId);
      await refreshAfterCandidateNote(ctx, candidateId);
    },
    { successMessage: "Note deleted." }
  );
}

export async function createCandidate(ctx: AtsStoreContext, payload: NewCandidateProfile) {
  return ctx.runAction(
    "Failed to add candidate",
    async () => {
      const profile = await api.createCandidate(payload);
      await ctx.refreshTalentPool();
      await ctx.selectCandidate(profile.id);
      ctx.candidateModal = null;
      return profile;
    },
    {
      successMessage: (p) => `Added ${p.first_name} ${p.last_name} to Talent Pool.`,
      rethrow: true,
    }
  );
}

export async function updateCandidate(
  ctx: AtsStoreContext,
  candidateId: string,
  payload: UpdateCandidateProfile
) {
  await ctx.runAction(
    "Failed to update candidate",
    async () => {
      await api.updateCandidate(candidateId, payload);
      await Promise.all([
        ctx.refreshBoard(),
        ctx.refreshTalentPool(),
        ctx.refreshCachedCandidate(candidateId),
        ctx.refreshTags(),
      ]);
    },
    { successMessage: "Candidate profile updated.", rethrow: true }
  );
}

export async function setCandidateStatus(
  ctx: AtsStoreContext,
  candidateId: string,
  status: "active" | "archived"
) {
  const existing =
    ctx.talentPool.find((c) => c.id === candidateId) ??
    ctx.candidateDetailsCache[candidateId]?.profile;
  if (!existing) return;
  const fullName = `${existing.first_name} ${existing.last_name}`.trim();
  await ctx.runAction(
    `Failed to ${status === "archived" ? "archive" : "unarchive"} candidate`,
    async () => {
      await api.updateCandidate(candidateId, toUpdateCandidateProfile(existing, { status }));
      await Promise.all([
        ctx.refreshTalentPool(),
        ctx.refreshCachedCandidate(candidateId),
      ]);
    },
    {
      successMessage:
        status === "archived" ? `Archived ${fullName}.` : `Unarchived ${fullName}.`,
    }
  );
}

export async function deleteCandidate(ctx: AtsStoreContext, candidateId: string) {
  await ctx.runAction(
    "Failed to delete candidate",
    async () => {
      await api.deleteCandidate(candidateId);
      ctx.closeCandidateTab(candidateId);
      await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool(), ctx.refreshTags()]);
    },
    { successMessage: "Candidate deleted." }
  );
}

export async function reparseCandidateResume(
  ctx: AtsStoreContext,
  candidateId: string,
  resumeId: string,
  ocrEngine: string
) {
  return ctx.runAction(
    "Re-parse failed",
    async () => {
      const reqId = nextRequestId(ctx, `candidate:${candidateId}`);
      const updated = await api.reparseCandidateResume(candidateId, resumeId, ocrEngine);
      if (
        isCurrentRequest(ctx, `candidate:${candidateId}`, reqId) &&
        (ctx.openTalentIds.includes(candidateId) || ctx.selectedCandidateId === candidateId)
      ) {
        ctx.candidateDetailsCache = {
          ...ctx.candidateDetailsCache,
          [candidateId]: updated,
        };
      }
      await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
      return updated;
    },
    { rethrow: true }
  );
}

export async function updateCandidateResumeText(
  ctx: AtsStoreContext,
  candidateId: string,
  resumeId: string,
  rawText: string
) {
  return ctx.runAction(
    "Failed to save CV text",
    async () => {
      const reqId = nextRequestId(ctx, `candidate:${candidateId}`);
      const updated = await api.updateCandidateResumeText(candidateId, resumeId, rawText);
      if (
        isCurrentRequest(ctx, `candidate:${candidateId}`, reqId) &&
        (ctx.openTalentIds.includes(candidateId) || ctx.selectedCandidateId === candidateId)
      ) {
        ctx.candidateDetailsCache = {
          ...ctx.candidateDetailsCache,
          [candidateId]: updated,
        };
      }
      await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
      return updated;
    },
    { rethrow: true }
  );
}
