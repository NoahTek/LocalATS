import { api } from "../api";
import type { AtsStoreContext } from "./context";

export async function loadEventNotes(ctx: AtsStoreContext, eventId: number) {
  try {
    const notes = await api.listEventNotes(eventId);
    ctx.eventNotesCache = { ...ctx.eventNotesCache, [eventId]: notes };
  } catch {
    // ignore
  }
}

export async function addEventNote(
  ctx: AtsStoreContext,
  eventId: number,
  content: string,
  pinned = false
) {
  await api.addEventNote(eventId, content, pinned);
  ctx.eventNotesCache = {
    ...ctx.eventNotesCache,
    [eventId]: await api.listEventNotes(eventId),
  };
}

export async function updateEventNote(
  ctx: AtsStoreContext,
  eventId: number,
  noteId: number,
  content: string,
  pinned = false
) {
  await api.updateEventNote(noteId, content, pinned);
  ctx.eventNotesCache = {
    ...ctx.eventNotesCache,
    [eventId]: await api.listEventNotes(eventId),
  };
}

export async function deleteEventNote(
  ctx: AtsStoreContext,
  eventId: number,
  noteId: number
) {
  await api.deleteEventNote(noteId);
  const existing = ctx.eventNotesCache[eventId] ?? [];
  ctx.eventNotesCache = {
    ...ctx.eventNotesCache,
    [eventId]: existing.filter((n) => n.id !== noteId),
  };
}
