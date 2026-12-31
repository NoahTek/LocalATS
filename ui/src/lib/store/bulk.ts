import { api, type CandidateProfile } from "../api";
import { formatError } from "../format";
import { toUpdateCandidateProfile, type AtsStoreContext } from "./context";

const BULK_CONCURRENCY = 5;

async function resolveCandidateProfile(
  ctx: AtsStoreContext,
  byId: Map<string, CandidateProfile>,
  id: string
): Promise<CandidateProfile> {
  const cached = byId.get(id) ?? ctx.candidateDetailsCache?.[id]?.profile;
  if (cached) return cached;
  const details = await api.getCandidateDetails(id);
  if (!details?.profile) {
    throw new Error(`Candidate not found (${id})`);
  }
  return details.profile;
}

interface BulkResult<T> {
  succeeded: T[];
  failures: unknown[];
}

async function runInChunks<T>(items: T[], fn: (item: T) => Promise<void>): Promise<BulkResult<T>> {
  const succeeded: T[] = [];
  const failures: unknown[] = [];
  for (let i = 0; i < items.length; i += BULK_CONCURRENCY) {
    const chunk = items.slice(i, i + BULK_CONCURRENCY);
    const settled = await Promise.allSettled(chunk.map(fn));
    settled.forEach((result, idx) => {
      if (result.status === "fulfilled") {
        succeeded.push(chunk[idx]);
      } else {
        failures.push(result.reason);
      }
    });
  }
  return { succeeded, failures };
}

export async function bulkUpdateCandidates(
  ctx: AtsStoreContext,
  candidateIds: string[],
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

  const { succeeded, failures } = await runInChunks(candidateIds, async (id) => {
    const existing = await resolveCandidateProfile(ctx, byId, id);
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
  });

  await Promise.all([
    ctx.refreshBoard(),
    ctx.refreshTalentPool(),
    ctx.refreshTags(),
    ...succeeded.map((id) => ctx.refreshCachedCandidate(id)),
  ]);

  if (failures.length === 0) {
    ctx.showNotice(
      "success",
      `Updated ${succeeded.length} candidate${succeeded.length === 1 ? "" : "s"}.`
    );
    return;
  }

  const firstError = failures[0];
  if (succeeded.length > 0) {
    ctx.showNotice(
      "error",
      `Updated ${succeeded.length} candidate(s); ${failures.length} failed: ${formatError(firstError)}`
    );
  } else {
    ctx.showNotice("error", `Bulk update failed: ${formatError(firstError)}`);
  }
  throw firstError;
}

export async function bulkSetCandidateStatus(
  ctx: AtsStoreContext,
  candidateIds: string[],
  status: "active" | "archived"
) {
  if (candidateIds.length === 0) return;
  const byId = new Map(ctx.talentPool.map((c) => [c.id, c]));

  const { succeeded, failures } = await runInChunks(candidateIds, async (id) => {
    const existing = await resolveCandidateProfile(ctx, byId, id);
    await api.updateCandidate(id, toUpdateCandidateProfile(existing, { status }));
  });

  await Promise.all([
    ctx.refreshTalentPool(),
    ...succeeded.map((id) => ctx.refreshCachedCandidate(id)),
  ]);

  const verb = status === "archived" ? "Archived" : "Unarchived";
  if (failures.length === 0) {
    ctx.showNotice(
      "success",
      `${verb} ${succeeded.length} candidate${succeeded.length === 1 ? "" : "s"}.`
    );
  } else if (succeeded.length > 0) {
    ctx.showNotice(
      "error",
      `${verb} ${succeeded.length} candidate(s); ${failures.length} failed: ${formatError(failures[0])}`
    );
  } else {
    ctx.showNotice(
      "error",
      `Failed to ${status === "archived" ? "archive" : "unarchive"} candidates: ${formatError(failures[0])}`
    );
  }
}

export async function bulkDeleteCandidates(ctx: AtsStoreContext, candidateIds: string[]) {
  if (candidateIds.length === 0) return;
  const { succeeded, failures } = await runInChunks(candidateIds, async (id) => {
    await api.deleteCandidate(id);
  });

  for (const id of succeeded) {
    ctx.closeCandidateTab(id);
  }

  await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool(), ctx.refreshTags()]);

  if (failures.length === 0) {
    ctx.showNotice(
      "success",
      `Deleted ${succeeded.length} candidate${succeeded.length === 1 ? "" : "s"}.`
    );
  } else if (succeeded.length > 0) {
    ctx.showNotice(
      "error",
      `Deleted ${succeeded.length} candidate(s); ${failures.length} failed: ${formatError(failures[0])}`
    );
  } else {
    ctx.showNotice("error", `Bulk delete failed: ${formatError(failures[0])}`);
  }
}
