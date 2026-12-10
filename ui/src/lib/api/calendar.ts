import { apiFetch, apiJson, isTauri, tauriInvoke } from "./client";
import type {
  CalendarEventFilter,
  CalendarEventItem,
  EventNote,
  NewCalendarEvent,
  UpdateCalendarEvent,
  UpdateCheckResult,
} from "./types";

function compareSemver(a: string, b: string): number {
  const pa = a.split(".").map((n) => parseInt(n, 10) || 0);
  const pb = b.split(".").map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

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
      params.set("candidate_profile_id", String(filter.candidate_profile_id));
    }
    if (filter?.job_id != null) params.set("job_id", String(filter.job_id));
    if (filter?.client_id != null) params.set("client_id", String(filter.client_id));
    const qs = params.toString();
    return apiFetch<CalendarEventItem[]>(`/api/calendar-events${qs ? `?${qs}` : ""}`);
  },

  createCalendarEvent: (event: NewCalendarEvent) =>
    isTauri
      ? tauriInvoke<CalendarEventItem>("create_calendar_event", { event })
      : apiJson<CalendarEventItem>("/api/calendar-events", "POST", event),

  updateCalendarEvent: (eventId: number, patch: UpdateCalendarEvent) =>
    isTauri
      ? tauriInvoke<CalendarEventItem>("update_calendar_event", { eventId, patch })
      : apiJson<CalendarEventItem>(`/api/calendar-events/${eventId}`, "PATCH", patch),

  deleteCalendarEvent: (eventId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_calendar_event", { eventId })
      : apiFetch<void>(`/api/calendar-events/${eventId}`, { method: "DELETE" }),

  listEventNotes: (eventId: number) =>
    isTauri
      ? tauriInvoke<EventNote[]>("list_event_notes", { eventId })
      : apiFetch<EventNote[]>(`/api/calendar-events/${eventId}/notes`),

  addEventNote: (eventId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<EventNote>("add_event_note", { eventId, content, pinned })
      : apiJson<EventNote>(`/api/calendar-events/${eventId}/notes`, "POST", { content, pinned }),

  updateEventNote: (noteId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<EventNote>("update_event_note", { noteId, content, pinned })
      : apiJson<EventNote>(`/api/event-notes/${noteId}`, "PATCH", { content, pinned }),

  deleteEventNote: (noteId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_event_note", { noteId })
      : apiFetch<void>(`/api/event-notes/${noteId}`, { method: "DELETE" }),

  checkForUpdates: async (currentVersion: string): Promise<UpdateCheckResult> => {
    const res = await fetch(
      "https://api.github.com/repos/NoahTek/LocalATS/releases/latest",
      { headers: { Accept: "application/vnd.github+json" } }
    );
    if (res.status === 404) {
      return {
        status: "no_releases",
        currentVersion,
        latestVersion: null,
        releaseUrl: "https://github.com/NoahTek/LocalATS/releases",
      };
    }
    if (!res.ok) {
      throw new Error(`GitHub API returned ${res.status}`);
    }
    const data = (await res.json()) as {
      tag_name?: string;
      html_url?: string;
    };
    const latestRaw = (data.tag_name ?? "").replace(/^v/i, "").trim();
    const currentClean = currentVersion.replace(/^v/i, "").trim();
    const hasUpdate = latestRaw.length > 0 && compareSemver(latestRaw, currentClean) > 0;
    return {
      status: hasUpdate ? "update_available" : "up_to_date",
      currentVersion: currentClean,
      latestVersion: latestRaw || null,
      releaseUrl: data.html_url ?? "https://github.com/NoahTek/LocalATS/releases",
    };
  },
};
