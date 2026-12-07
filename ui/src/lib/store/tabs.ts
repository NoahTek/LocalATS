import { api, type CalendarEventItem } from "../api";
import { removeTabId, type InspectorEntity } from "../store-types";
import type { AtsStoreContext } from "./context";

export function omitKey<T>(record: Record<number, T>, id: number): Record<number, T> {
  const { [id]: _, ...rest } = record;
  return rest;
}

export function ensureValidInspectorEntity(ctx: AtsStoreContext) {
  const counts: Record<InspectorEntity, number> = {
    talent: ctx.openTalentIds.length,
    job: ctx.openJobIds.length,
    client: ctx.openClientIds.length,
    event: ctx.openEventIds.length,
  };
  if (counts[ctx.inspectorEntity] > 0) return;
  const fallback = (["talent", "job", "client"] as InspectorEntity[]).find(
    (k) => counts[k] > 0
  );
  if (fallback) {
    ctx.inspectorEntity = fallback;
  }
}

function applyInspectorOpen(
  ctx: AtsStoreContext,
  entity: InspectorEntity,
  opts?: { focus?: boolean; expand?: boolean }
) {
  if (opts?.focus ?? true) {
    ctx.inspectorEntity = entity;
  }
  if (opts?.expand ?? true) {
    ctx.inspectorCollapsed = false;
  }
}

function prepareInspectorTab(
  ctx: AtsStoreContext,
  entity: "talent" | "job" | "client",
  id: number,
  opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
) {
  if (opts?.edit) {
    ctx.pendingEditTarget = { kind: entity === "talent" ? "candidate" : entity, id };
  }
  if (opts?.focusNote) {
    ctx.inspectorTab = "summary";
    ctx.pendingFocusNote = true;
  }
  applyInspectorOpen(ctx, entity, opts);
}

export async function openCandidateTab(
  ctx: AtsStoreContext,
  candidateId: number,
  opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
) {
  if (!ctx.openTalentIds.includes(candidateId)) {
    ctx.openTalentIds = [...ctx.openTalentIds, candidateId];
  }
  ctx.selectedCandidateId = candidateId;
  prepareInspectorTab(ctx, "talent", candidateId, opts);
  const details = await api.getCandidateDetails(candidateId);
  if (details) {
    ctx.candidateDetailsCache = { ...ctx.candidateDetailsCache, [candidateId]: details };
  }
}

export function closeCandidateTab(ctx: AtsStoreContext, candidateId: number) {
  const { nextIds, nextActive } = removeTabId(
    ctx.openTalentIds,
    candidateId,
    ctx.selectedCandidateId
  );
  ctx.openTalentIds = nextIds;
  ctx.selectedCandidateId = nextActive;
  ctx.candidateDetailsCache = omitKey(ctx.candidateDetailsCache, candidateId);
  ensureValidInspectorEntity(ctx);
}

export async function openJobTab(
  ctx: AtsStoreContext,
  jobId: number,
  opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
) {
  if (!ctx.openJobIds.includes(jobId)) {
    ctx.openJobIds = [...ctx.openJobIds, jobId];
  }
  ctx.inspectedJobId = jobId;
  prepareInspectorTab(ctx, "job", jobId, opts);
  if (!(jobId in ctx.allJobsCache)) {
    const all = await api.listJobs(null);
    const nextCache = { ...ctx.allJobsCache };
    for (const j of all) nextCache[j.id] = j;
    ctx.allJobsCache = nextCache;
  }
  const [board, notes] = await Promise.all([api.getJobBoard(jobId), api.listJobNotes(jobId)]);
  ctx.jobBoardsCache = { ...ctx.jobBoardsCache, [jobId]: board };
  ctx.jobNotesCache = { ...ctx.jobNotesCache, [jobId]: notes };
}

export function closeJobTab(ctx: AtsStoreContext, jobId: number) {
  const { nextIds, nextActive } = removeTabId(ctx.openJobIds, jobId, ctx.inspectedJobId);
  ctx.openJobIds = nextIds;
  ctx.inspectedJobId = nextActive;
  ctx.jobBoardsCache = omitKey(ctx.jobBoardsCache, jobId);
  ctx.jobNotesCache = omitKey(ctx.jobNotesCache, jobId);
  ensureValidInspectorEntity(ctx);
}

export async function openClientTab(
  ctx: AtsStoreContext,
  clientId: number,
  opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
) {
  if (!ctx.openClientIds.includes(clientId)) {
    ctx.openClientIds = [...ctx.openClientIds, clientId];
  }
  ctx.inspectedClientId = clientId;
  prepareInspectorTab(ctx, "client", clientId, opts);
  const [jobs, notes] = await Promise.all([api.listJobs(clientId), api.listClientNotes(clientId)]);
  ctx.clientJobsCache = { ...ctx.clientJobsCache, [clientId]: jobs };
  ctx.clientNotesCache = { ...ctx.clientNotesCache, [clientId]: notes };
}

export function closeClientTab(ctx: AtsStoreContext, clientId: number) {
  const { nextIds, nextActive } = removeTabId(
    ctx.openClientIds,
    clientId,
    ctx.inspectedClientId
  );
  ctx.openClientIds = nextIds;
  ctx.inspectedClientId = nextActive;
  ctx.clientJobsCache = omitKey(ctx.clientJobsCache, clientId);
  ctx.clientNotesCache = omitKey(ctx.clientNotesCache, clientId);
  ensureValidInspectorEntity(ctx);
}

export function closeAllTabs(ctx: AtsStoreContext, entity: InspectorEntity) {
  if (entity === "talent") {
    ctx.openTalentIds = [];
    ctx.selectedCandidateId = null;
    ctx.candidateDetailsCache = {};
  } else if (entity === "job") {
    ctx.openJobIds = [];
    ctx.inspectedJobId = null;
    ctx.jobBoardsCache = {};
    ctx.jobNotesCache = {};
  } else {
    ctx.openClientIds = [];
    ctx.inspectedClientId = null;
    ctx.clientJobsCache = {};
    ctx.clientNotesCache = {};
  }
  ensureValidInspectorEntity(ctx);
}

export function openEventTab(
  ctx: AtsStoreContext,
  event: CalendarEventItem,
  opts?: { focus?: boolean }
) {
  ctx.eventCache = { ...ctx.eventCache, [event.id]: event };
  if (!ctx.openEventIds.includes(event.id)) {
    ctx.openEventIds = [...ctx.openEventIds, event.id];
  }
  ctx.inspectedEventId = event.id;
  ctx.inspectorEntity = "event";
  if (opts?.focus ?? true) {
    ctx.inspectorCollapsed = false;
  }
  void ctx.loadEventNotes(event.id);
}

export function closeEventTab(ctx: AtsStoreContext, eventId: number) {
  const { nextIds, nextActive } = removeTabId(
    ctx.openEventIds,
    eventId,
    ctx.inspectedEventId
  );
  ctx.openEventIds = nextIds;
  ctx.inspectedEventId = nextActive;
  if (nextIds.length === 0 && ctx.inspectorEntity === "event") {
    if (ctx.openTalentIds.length > 0) ctx.inspectorEntity = "talent";
    else if (ctx.openJobIds.length > 0) ctx.inspectorEntity = "job";
    else if (ctx.openClientIds.length > 0) ctx.inspectorEntity = "client";
    else ctx.inspectorCollapsed = true;
  }
}
