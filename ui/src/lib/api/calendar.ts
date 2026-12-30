import { apiFetch, apiJson, isTauri, tauriInvoke } from "./client.ts";
import type {
  CalendarEventFilter,
  CalendarEventItem,
  EventNote,
  NewCalendarEvent,
  UpdateCalendarEvent,
} from "./types.ts";

export const calendarApi = {
  listCalendarEvents: (filter?: CalendarEventFilter) => {
    if (isTauri) {
      return tauriInvoke<CalendarEventItem[]>("list_calendar_events", {
        filter: filter ?? null,
      });
    }
    const params = new URLSearchParams();
    if (filter?.start) params.set("start", filter.start);
    if (filter?.end) params.set("end", filter.end);
    if (filter?.event_type) params.set("event_type", filter.event_type);
    if (filter?.status) params.set("status", filter.status);
    if (filter?.candidate_profile_id != null) {
      params.set("candidate_profile_id", filter.candidate_profile_id);
    }
    if (filter?.job_id != null) params.set("job_id", filter.job_id);
    if (filter?.client_id != null) params.set("client_id", filter.client_id);
    const qs = params.toString();
    return apiFetch<CalendarEventItem[]>(`/api/calendar-events${qs ? `?${qs}` : ""}`);
  },

  createCalendarEvent: (event: NewCalendarEvent) =>
    isTauri
      ? tauriInvoke<CalendarEventItem>("create_calendar_event", { event })
      : apiJson<CalendarEventItem>("/api/calendar-events", "POST", event),

  updateCalendarEvent: (eventId: string, patch: UpdateCalendarEvent) =>
    isTauri
      ? tauriInvoke<CalendarEventItem>("update_calendar_event", { eventId, patch })
      : apiJson<CalendarEventItem>(`/api/calendar-events/${encodeURIComponent(eventId)}`, "PATCH", patch),

  deleteCalendarEvent: (eventId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_calendar_event", { eventId })
      : apiFetch<void>(`/api/calendar-events/${encodeURIComponent(eventId)}`, { method: "DELETE" }),

  listEventNotes: (eventId: string) =>
    isTauri
      ? tauriInvoke<EventNote[]>("list_event_notes", { eventId })
      : apiFetch<EventNote[]>(`/api/calendar-events/${encodeURIComponent(eventId)}/notes`),

  addEventNote: (eventId: string, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<EventNote>("add_event_note", { eventId, content, pinned })
      : apiJson<EventNote>(`/api/calendar-events/${encodeURIComponent(eventId)}/notes`, "POST", { content, pinned }),

  updateEventNote: (noteId: string, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<EventNote>("update_event_note", { noteId, content, pinned })
      : apiJson<EventNote>(`/api/event-notes/${encodeURIComponent(noteId)}`, "PATCH", { content, pinned }),

  deleteEventNote: (noteId: string) =>
    isTauri
      ? tauriInvoke<void>("delete_event_note", { noteId })
      : apiFetch<void>(`/api/event-notes/${encodeURIComponent(noteId)}`, { method: "DELETE" }),
};
