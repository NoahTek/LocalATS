import { api, type CandidateProfile, type Client, type Job } from "../api";
import type { CalendarModalState } from "../store-types";
import type { AtsStoreContext } from "./context";

export function openCandidateModal(ctx: AtsStoreContext, candidate?: CandidateProfile) {
  ctx.candidateModal = { candidate };
}

export async function openCandidateEditModal(ctx: AtsStoreContext, candidateId: string) {
  const cached =
    ctx.candidateDetailsCache[candidateId]?.profile ??
    ctx.talentPool.find((c) => c.id === candidateId);
  if (cached) {
    openCandidateModal(ctx, cached);
    return;
  }
  await ctx.runAction("Failed to load candidate details", async () => {
    const details = await api.getCandidateDetails(candidateId);
    if (details) {
      ctx.candidateDetailsCache = {
        ...ctx.candidateDetailsCache,
        [candidateId]: details,
      };
      openCandidateModal(ctx, details.profile);
    }
  });
}

export function closeCandidateModal(ctx: AtsStoreContext) {
  ctx.candidateModal = null;
}

export function openClientModal(ctx: AtsStoreContext, client?: Client) {
  ctx.clientModal = { client };
}

export function closeClientModal(ctx: AtsStoreContext) {
  ctx.clientModal = null;
}

export function openJobModal(
  ctx: AtsStoreContext,
  opts: { job?: Job; defaultClientId?: string } = {}
) {
  ctx.jobModal = opts;
}

export function closeJobModal(ctx: AtsStoreContext) {
  ctx.jobModal = null;
}

export function openCalendarEventModal(ctx: AtsStoreContext, initial: CalendarModalState = {}) {
  ctx.calendarModal = initial;
}

export function closeCalendarEventModal(ctx: AtsStoreContext) {
  ctx.calendarModal = null;
}
