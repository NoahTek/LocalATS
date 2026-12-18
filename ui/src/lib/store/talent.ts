import { api, type NewCandidateProfile, type UpdateCandidateProfile } from "../api";
import type { AtsStoreContext } from "./context";

export async function refreshTalentPool(ctx: AtsStoreContext) {
  ctx.talentPool = await api.queryTalentPool(
    ctx.searchQuery,
    ctx.sourceFilter,
    200,
    ctx.talentStatusFilter
  );
}

export async function setTalentStatusFilter(
  ctx: AtsStoreContext,
  status: "active" | "archived"
) {
  ctx.talentStatusFilter = status;
  await ctx.refreshTalentPool();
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

export async function updateSource(ctx: AtsStoreContext, sourceId: number, label: string) {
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

export async function deleteSource(ctx: AtsStoreContext, sourceId: number) {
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

export async function updateTag(ctx: AtsStoreContext, tagId: number, name: string) {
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

export async function deleteTag(ctx: AtsStoreContext, tagId: number) {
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
  await ctx.refreshTalentPool();
}

export async function deleteResume(ctx: AtsStoreContext, resumeId: number, candidateId: number) {
  await ctx.runAction(
    "Failed to delete CV",
    async () => {
      await api.deleteCandidateResume(resumeId);
      await Promise.all([ctx.refreshTalentPool(), ctx.refreshCachedCandidate(candidateId)]);
    },
    { successMessage: "CV deleted." }
  );
}

async function refreshAfterCandidateNote(ctx: AtsStoreContext, candidateId: number) {
  await ctx.refreshCachedCandidate(candidateId);
  if (ctx.selectedJobId != null) {
    await ctx.refreshBoard();
  }
}

export async function addQuickNote(
  ctx: AtsStoreContext,
  candidateId: number,
  content: string,
  jobApplicationId?: number | null,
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
  candidateId: number,
  noteId: number,
  content: string,
  jobApplicationId?: number | null,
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

export async function deleteNote(ctx: AtsStoreContext, candidateId: number, noteId: number) {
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
  const profile = await api.createCandidate(payload);
  await ctx.refreshTalentPool();
  await ctx.selectCandidate(profile.id);
  ctx.candidateModal = null;
  ctx.showNotice("success", `Added ${profile.first_name} ${profile.last_name} to Talent Pool.`);
  return profile;
}

export async function updateCandidate(
  ctx: AtsStoreContext,
  candidateId: number,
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
  candidateId: number,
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
      await api.updateCandidate(candidateId, {
        first_name: existing.first_name,
        last_name: existing.last_name,
        email: existing.email,
        phone: existing.phone,
        linkedin_url: existing.linkedin_url,
        current_company: existing.current_company,
        current_title: existing.current_title,
        location: existing.location,
        highest_education: existing.highest_education,
        educations_json: existing.educations_json,
        total_experience_years: existing.total_experience_years,
        experiences_json: existing.experiences_json,
        additional_links_json: existing.additional_links_json,
        certifications_json: existing.certifications_json,
        languages_json: existing.languages_json,
        source: existing.source,
        tags: existing.tags,
        notes: existing.notes,
        status,
      });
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

export async function deleteCandidate(ctx: AtsStoreContext, candidateId: number) {
  await ctx.runAction(
    "Failed to delete candidate",
    async () => {
      await api.deleteCandidate(candidateId);
      ctx.closeCandidateTab(candidateId);
      await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
    },
    { successMessage: "Candidate deleted." }
  );
}

export async function reparseCandidateResume(
  ctx: AtsStoreContext,
  candidateId: number,
  resumeId: number,
  ocrEngine: string
) {
  const updated = await api.reparseCandidateResume(candidateId, resumeId, ocrEngine);
  ctx.candidateDetailsCache = {
    ...ctx.candidateDetailsCache,
    [candidateId]: updated,
  };
  await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
  return updated;
}

export async function updateCandidateResumeText(
  ctx: AtsStoreContext,
  candidateId: number,
  resumeId: number,
  rawText: string
) {
  const updated = await api.updateCandidateResumeText(candidateId, resumeId, rawText);
  ctx.candidateDetailsCache = {
    ...ctx.candidateDetailsCache,
    [candidateId]: updated,
  };
  await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
  return updated;
}
