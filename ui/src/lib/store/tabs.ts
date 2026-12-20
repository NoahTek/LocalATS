import { api, type CalendarEventItem } from "../api";
import { omitKey, removeTabId, type InspectorEntity } from "../store-types";
import { isCurrentRequest, nextRequestId, type AtsStoreContext } from "./context";

function ensureValidInspectorEntity(ctx: AtsStoreContext) {
  const counts: Record<InspectorEntity, number> = {
    talent: ctx.openTalentIds.length,
    job: ctx.openJobIds.length,
    client: ctx.openClientIds.length,
    event: ctx.openEventIds.length,
  };
  if (counts[ctx.inspectorEntity] > 0) return;
  const fallback = (["talent", "job", "client", "event"] as InspectorEntity[]).find(
    (k) => counts[k] > 0
  );
  if (fallback) {
    ctx.inspectorEntity = fallback;
  } else {
    ctx.inspectorCollapsed = true;
    ctx.inspectorMaximized = false;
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
  _id: number,
  opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
) {
  if (opts?.focusNote) {
    ctx.inspectorTab = "summary";
    ctx.pendingFocusNote = true;
  }
  applyInspectorOpen(ctx, entity, opts);
}

export async function openCandidateTab(
  ctx: AtsStoreContext,
  candidateId: number,
  opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
) {
  if (!ctx.openTalentIds.includes(candidateId)) {
    ctx.openTalentIds = [...ctx.openTalentIds, candidateId];
  }
  ctx.selectedCandidateId = candidateId;
  prepareInspectorTab(ctx, "talent", candidateId, opts);
  const reqId = nextRequestId(ctx, `candidate:${candidateId}`);
  await ctx.runAction("Failed to load candidate", async () => {
    const details = await api.getCandidateDetails(candidateId);
    if (!isCurrentRequest(ctx, `candidate:${candidateId}`, reqId)) return;
    if (!ctx.openTalentIds.includes(candidateId) && ctx.selectedCandidateId !== candidateId) {
      return;
    }
    if (details) {
      ctx.candidateDetailsCache = { ...ctx.candidateDetailsCache, [candidateId]: details };
    }
  });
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
  opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
) {
  if (!ctx.openJobIds.includes(jobId)) {
    ctx.openJobIds = [...ctx.openJobIds, jobId];
  }
  ctx.inspectedJobId = jobId;
  prepareInspectorTab(ctx, "job", jobId, opts);
  const reqId = nextRequestId(ctx, `job:${jobId}`);
  await ctx.runAction("Failed to load requisition", async () => {
    if (!(jobId in ctx.allJobsCache)) {
      const all = await api.listJobs(null);
      if (!isCurrentRequest(ctx, `job:${jobId}`, reqId) || !ctx.openJobIds.includes(jobId)) return;
      const nextCache = { ...ctx.allJobsCache };
      for (const j of all) nextCache[j.id] = j;
      if (!(jobId in nextCache)) {
        const archived = await api.listArchivedJobs(null);
        if (!isCurrentRequest(ctx, `job:${jobId}`, reqId) || !ctx.openJobIds.includes(jobId)) return;
        for (const j of archived) nextCache[j.id] = j;
      }
      ctx.allJobsCache = nextCache;
    }
    const [board, notes, attachments] = await Promise.all([
      api.getJobBoard(jobId),
      api.listJobNotes(jobId),
      api.listJobAttachments(jobId),
    ]);
    if (!isCurrentRequest(ctx, `job:${jobId}`, reqId) || !ctx.openJobIds.includes(jobId)) return;
    ctx.jobBoardsCache = { ...ctx.jobBoardsCache, [jobId]: board };
    ctx.jobNotesCache = { ...ctx.jobNotesCache, [jobId]: notes };
    ctx.jobAttachmentsCache = { ...ctx.jobAttachmentsCache, [jobId]: attachments };
  });
}

export function closeJobTab(ctx: AtsStoreContext, jobId: number) {
  const { nextIds, nextActive } = removeTabId(ctx.openJobIds, jobId, ctx.inspectedJobId);
  ctx.openJobIds = nextIds;
  ctx.inspectedJobId = nextActive;
  ctx.jobBoardsCache = omitKey(ctx.jobBoardsCache, jobId);
  ctx.jobNotesCache = omitKey(ctx.jobNotesCache, jobId);
  ctx.jobAttachmentsCache = omitKey(ctx.jobAttachmentsCache, jobId);
  ensureValidInspectorEntity(ctx);
}

export async function openClientTab(
  ctx: AtsStoreContext,
  clientId: number,
  opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
) {
  if (!ctx.openClientIds.includes(clientId)) {
    ctx.openClientIds = [...ctx.openClientIds, clientId];
  }
  ctx.inspectedClientId = clientId;
  prepareInspectorTab(ctx, "client", clientId, opts);
  const reqId = nextRequestId(ctx, `client:${clientId}`);
  await ctx.runAction("Failed to load client", async () => {
    const [jobs, notes] = await Promise.all([api.listJobs(clientId), api.listClientNotes(clientId)]);
    if (!isCurrentRequest(ctx, `client:${clientId}`, reqId) || !ctx.openClientIds.includes(clientId)) {
      return;
    }
    ctx.clientJobsCache = { ...ctx.clientJobsCache, [clientId]: jobs };
    ctx.clientNotesCache = { ...ctx.clientNotesCache, [clientId]: notes };
  });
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
    ctx.jobAttachmentsCache = {};
  } else if (entity === "client") {
    ctx.openClientIds = [];
    ctx.inspectedClientId = null;
    ctx.clientJobsCache = {};
    ctx.clientNotesCache = {};
  } else {
    ctx.openEventIds = [];
    ctx.inspectedEventId = null;
    ctx.eventCache = {};
    ctx.eventNotesCache = {};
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
  const reqId = nextRequestId(ctx, `event:${event.id}`);
  void ctx.runAction("Failed to load event notes", async () => {
    const notes = await api.listEventNotes(event.id);
    if (!isCurrentRequest(ctx, `event:${event.id}`, reqId) || !ctx.openEventIds.includes(event.id)) {
      return;
    }
    ctx.eventNotesCache = { ...ctx.eventNotesCache, [event.id]: notes };
  });
}

export function closeEventTab(ctx: AtsStoreContext, eventId: number) {
  const { nextIds, nextActive } = removeTabId(
    ctx.openEventIds,
    eventId,
    ctx.inspectedEventId
  );
  ctx.openEventIds = nextIds;
  ctx.inspectedEventId = nextActive;
  ctx.eventCache = omitKey(ctx.eventCache, eventId);
  ctx.eventNotesCache = omitKey(ctx.eventNotesCache, eventId);
  ensureValidInspectorEntity(ctx);
}
