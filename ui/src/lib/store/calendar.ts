import { api } from "../api";
import type { AtsStoreContext } from "./context";

export async function loadEventNotes(ctx: AtsStoreContext, eventId: number) {
  await ctx.runAction("Failed to load event notes", async () => {
    const notes = await api.listEventNotes(eventId);
    ctx.eventNotesCache = { ...ctx.eventNotesCache, [eventId]: notes };
  });
}

export async function addEventNote(
  ctx: AtsStoreContext,
  eventId: number,
  content: string,
  pinned = false
) {
  await ctx.runAction(
    "Failed to save event note",
    async () => {
      await api.addEventNote(eventId, content, pinned);
      ctx.eventNotesCache = {
        ...ctx.eventNotesCache,
        [eventId]: await api.listEventNotes(eventId),
      };
    },
    { successMessage: "Event note saved." }
  );
}

export async function updateEventNote(
  ctx: AtsStoreContext,
  eventId: number,
  noteId: number,
  content: string,
  pinned = false
) {
  await ctx.runAction(
    "Failed to update event note",
    async () => {
      await api.updateEventNote(noteId, content, pinned);
      ctx.eventNotesCache = {
        ...ctx.eventNotesCache,
        [eventId]: await api.listEventNotes(eventId),
      };
    },
    { successMessage: "Event note updated." }
  );
}

export async function deleteEventNote(
  ctx: AtsStoreContext,
  eventId: number,
  noteId: number
) {
  await ctx.runAction(
    "Failed to delete event note",
    async () => {
      await api.deleteEventNote(noteId);
      const existing = ctx.eventNotesCache[eventId] ?? [];
      ctx.eventNotesCache = {
        ...ctx.eventNotesCache,
        [eventId]: existing.filter((n) => n.id !== noteId),
      };
    },
    { successMessage: "Event note deleted." }
  );
}
