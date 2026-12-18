import { api } from "../api";
import { formatError } from "../format";
import { toUpdateCandidateProfile, type AtsStoreContext } from "./context";

const BULK_CONCURRENCY = 5;

async function runInChunks<T>(items: T[], fn: (item: T) => Promise<void>): Promise<void> {
  for (let i = 0; i < items.length; i += BULK_CONCURRENCY) {
    await Promise.all(items.slice(i, i + BULK_CONCURRENCY).map(fn));
  }
}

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
    await runInChunks(candidateIds, async (id) => {
      const existing = byId.get(id);
      if (!existing) return;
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
      await api.updateCandidate(
        id,
        toUpdateCandidateProfile(existing, {
          current_company: patch.current_company,
          current_title: patch.current_title,
          source: patch.source,
          tags: nextTags,
        })
      );
      updatedCount += 1;
    });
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
    ctx.showNotice("error", `Bulk update failed after ${updatedCount} candidate(s): ${formatError(e)}`);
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
    await runInChunks(candidateIds, async (id) => {
      const existing = byId.get(id);
      if (!existing) return;
      await api.updateCandidate(id, toUpdateCandidateProfile(existing, { status }));
      updatedCount += 1;
    });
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
      `Failed to ${status === "archived" ? "archive" : "unarchive"} candidates: ${formatError(err)}`
    );
  }
}

export async function bulkDeleteCandidates(ctx: AtsStoreContext, candidateIds: number[]) {
  if (candidateIds.length === 0) return;
  let deletedCount = 0;
  try {
    await runInChunks(candidateIds, async (id) => {
      await api.deleteCandidate(id);
      ctx.closeCandidateTab(id);
      deletedCount += 1;
    });
    await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
    ctx.showNotice(
      "success",
      `Deleted ${deletedCount} candidate${deletedCount === 1 ? "" : "s"}.`
    );
  } catch (e) {
    ctx.showNotice("error", `Bulk delete failed after ${deletedCount} candidate(s): ${formatError(e)}`);
    await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
  }
}
