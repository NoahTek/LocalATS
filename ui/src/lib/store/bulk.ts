import { api } from "../api";
import type { AtsStoreContext } from "./context";

export async function bulkUpdateCandidates(
  ctx: AtsStoreContext,
  candidateIds: number[],
  patch: {
    source?: string;
    current_company?: string | null;
    current_title?: string | null;
    tags?: string | null;
    tagMode?: "append" | "replace";
  }
) {
  if (candidateIds.length === 0) return;
  const byId = new Map(ctx.talentPool.map((c) => [c.id, c]));
  let updatedCount = 0;
  try {
    for (const id of candidateIds) {
      const existing = byId.get(id);
      if (!existing) continue;
      let nextTags = existing.tags;
      if (patch.tags !== undefined) {
        if (patch.tagMode === "append" && existing.tags) {
          const merged = new Set(
            [...existing.tags.split(","), ...(patch.tags ?? "").split(",")]
              .map((t) => t.trim())
              .filter(Boolean)
          );
          nextTags = merged.size > 0 ? Array.from(merged).join(", ") : null;
        } else {
          nextTags = patch.tags;
        }
      }
      await api.updateCandidate(id, {
        first_name: existing.first_name,
        last_name: existing.last_name,
        email: existing.email,
        phone: existing.phone,
        linkedin_url: existing.linkedin_url,
        current_company:
          patch.current_company !== undefined ? patch.current_company : existing.current_company,
        current_title:
          patch.current_title !== undefined ? patch.current_title : existing.current_title,
        source: patch.source !== undefined ? patch.source : existing.source,
        tags: nextTags,
        notes: existing.notes,
      });
      updatedCount += 1;
    }
    await Promise.all([
      ctx.refreshBoard(),
      ctx.refreshTalentPool(),
      ctx.refreshTags(),
      ...candidateIds.map((id) => ctx.refreshCachedCandidate(id)),
    ]);
    ctx.showNotice(
      "success",
      `Updated ${updatedCount} candidate${updatedCount === 1 ? "" : "s"}.`
    );
  } catch (e) {
    ctx.showNotice("error", `Bulk update failed after ${updatedCount} candidate(s): ${String(e)}`);
    await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
    throw e;
  }
}

export async function bulkSetCandidateStatus(
  ctx: AtsStoreContext,
  candidateIds: number[],
  status: "active" | "archived"
) {
  if (candidateIds.length === 0) return;
  const byId = new Map(ctx.talentPool.map((c) => [c.id, c]));
  let updatedCount = 0;
  try {
    for (const id of candidateIds) {
      const existing = byId.get(id);
      if (!existing) continue;
      await api.updateCandidate(id, {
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
      updatedCount += 1;
    }
    await Promise.all([
      ctx.refreshTalentPool(),
      ...candidateIds.map((id) => ctx.refreshCachedCandidate(id)),
    ]);
    const verb = status === "archived" ? "Archived" : "Unarchived";
    ctx.showNotice(
      "success",
      `${verb} ${updatedCount} candidate${updatedCount === 1 ? "" : "s"}.`
    );
  } catch (err) {
    ctx.showNotice(
      "error",
      `Failed to ${status === "archived" ? "archive" : "unarchive"} candidates: ${String(err)}`
    );
  }
}

export async function bulkDeleteCandidates(ctx: AtsStoreContext, candidateIds: number[]) {
  if (candidateIds.length === 0) return;
  let deletedCount = 0;
  try {
    for (const id of candidateIds) {
      await api.deleteCandidate(id);
      ctx.closeCandidateTab(id);
      deletedCount += 1;
    }
    await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
    ctx.showNotice(
      "success",
      `Deleted ${deletedCount} candidate${deletedCount === 1 ? "" : "s"}.`
    );
  } catch (e) {
    ctx.showNotice("error", `Bulk delete failed after ${deletedCount} candidate(s): ${String(e)}`);
    await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
  }
}
