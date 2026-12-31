import { api } from "../api";
import { isCurrentRequest, nextRequestId, type AtsStoreContext } from "./context";

async function refreshOpenEventNotes(ctx: AtsStoreContext, eventId: string) {
  if (!ctx.openEventIds.includes(eventId)) return;
  const reqId = nextRequestId(ctx, `event-notes:${eventId}`);
  const notes = await api.listEventNotes(eventId);
  if (
    !isCurrentRequest(ctx, `event-notes:${eventId}`, reqId) ||
    !ctx.openEventIds.includes(eventId)
  ) {
    return;
  }
  ctx.eventNotesCache = { ...ctx.eventNotesCache, [eventId]: notes };
}

export async function loadEventNotes(ctx: AtsStoreContext, eventId: string) {
  await ctx.runAction("Failed to load event notes", async () => {
    const reqId = nextRequestId(ctx, `event-notes:${eventId}`);
    const notes = await api.listEventNotes(eventId);
    if (
      !isCurrentRequest(ctx, `event-notes:${eventId}`, reqId) ||
      !ctx.openEventIds.includes(eventId)
    ) {
      return;
    }
    ctx.eventNotesCache = { ...ctx.eventNotesCache, [eventId]: notes };
  });
}

export async function addEventNote(
  ctx: AtsStoreContext,
  eventId: string,
  content: string,
  pinned = false
) {
  await ctx.runAction(
    "Failed to save event note",
    async () => {
      await api.addEventNote(eventId, content, pinned);
      await refreshOpenEventNotes(ctx, eventId);
    },
    { successMessage: "Event note saved." }
  );
}

export async function updateEventNote(
  ctx: AtsStoreContext,
  eventId: string,
  noteId: string,
  content: string,
  pinned = false
) {
  await ctx.runAction(
    "Failed to update event note",
    async () => {
      await api.updateEventNote(noteId, content, pinned);
      await refreshOpenEventNotes(ctx, eventId);
    },
    { successMessage: "Event note updated." }
  );
}

export async function deleteEventNote(
  ctx: AtsStoreContext,
  eventId: string,
  noteId: string
) {
  await ctx.runAction(
    "Failed to delete event note",
    async () => {
      await api.deleteEventNote(noteId);
      if (!ctx.openEventIds.includes(eventId)) return;
      const existing = ctx.eventNotesCache[eventId] ?? [];
      ctx.eventNotesCache = {
        ...ctx.eventNotesCache,
        [eventId]: existing.filter((n) => n.id !== noteId),
      };
    },
    { successMessage: "Event note deleted." }
  );
}
