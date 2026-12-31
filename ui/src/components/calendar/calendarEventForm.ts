import type {
  CalendarEventStatus,
  CalendarEventType,
  CandidatePoolEntry,
  Client,
  Job,
} from "../../lib/api";
import type { CalendarModalState } from "../../lib/store-types";

export interface SelectOption {
  value: string;
  label: string;
}

export const EVENT_TYPE_OPTIONS: SelectOption[] = [
  { value: "interview", label: "Interview" },
  { value: "follow_up", label: "Follow-up" },
  { value: "deadline", label: "Deadline" },
  { value: "other", label: "Other" },
];

export const EVENT_STATUS_OPTIONS: SelectOption[] = [
  { value: "unscheduled", label: "To be scheduled" },
  { value: "scheduled", label: "Scheduled" },
  { value: "completed", label: "Completed" },
  { value: "cancelled", label: "Cancelled" },
];

export interface CalendarEventFormState {
  title: string;
  eventType: CalendarEventType;
  status: CalendarEventStatus;
  allDay: boolean;
  startsLocal: string;
  endsLocal: string;
  location: string;
  description: string;
  candidateId: string;
  clientId: string;
  jobId: string;
}

export interface CalendarEventPayload {
  title: string;
  event_type: CalendarEventType;
  status: CalendarEventStatus;
  starts_at: string | null;
  ends_at: string | null;
  all_day: boolean;
  location: string | null;
  description: string | null;
  candidate_profile_id: string | null;
  job_id: string | null;
  client_id: string | null;
}

export function formatCandidateOptionLabel(c: CandidatePoolEntry): string {
  return `${c.first_name} ${c.last_name}`.trim() || c.email || `#${c.id}`;
}

export function buildCandidateOptions(
  candidates: CandidatePoolEntry[],
  knownCandidateLabels: Record<string, string>,
  candidateId: string,
  fallbackLabel?: string | null
): SelectOption[] {
  const opts = candidates.map((c) => ({
    value: String(c.id),
    label: formatCandidateOptionLabel(c),
  }));
  if (candidateId && !opts.some((o) => o.value === candidateId)) {
    const label = knownCandidateLabels[candidateId] ?? fallbackLabel ?? `#${candidateId}`;
    opts.unshift({ value: candidateId, label });
  }
  return [{ value: "", label: "None" }, ...opts];
}

export function toLocalDateTimeInput(iso: string): string {
  const d = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function toLocalDateInput(iso: string): string {
  const d = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function localInputToIso(val: string, isAllDay: boolean): string | null {
  const d = isAllDay
    ? (() => {
        const [y, m, day] = val.split("-").map(Number);
        return new Date(y, (m || 1) - 1, day || 1, 12, 0, 0);
      })()
    : new Date(val);
  return Number.isFinite(d.getTime()) ? d.toISOString() : null;
}

export function getNextDefaultRange(): { start: Date; end: Date } {
  const start = new Date();
  start.setMinutes(0, 0, 0);
  start.setHours(start.getHours() + 1);
  const end = new Date(start.getTime() + 45 * 60 * 1000);
  return { start, end };
}

export function computeAllDayToggleRange(
  startsLocal: string,
  nextAllDay: boolean
): { startsLocal: string; endsLocal: string } {
  const datePart = startsLocal
    ? startsLocal.slice(0, 10)
    : toLocalDateInput(new Date().toISOString());
  if (nextAllDay) {
    return { startsLocal: datePart, endsLocal: "" };
  }
  return {
    startsLocal: `${datePart}T10:00`,
    endsLocal: `${datePart}T10:45`,
  };
}

export function computeStatusChangeRange(
  nextStatus: CalendarEventStatus,
  allDay: boolean,
  startsLocal: string,
  endsLocal: string
): { startsLocal: string; endsLocal: string } {
  if (nextStatus !== "unscheduled" && !startsLocal) {
    const { start, end } = getNextDefaultRange();
    return {
      startsLocal: allDay
        ? toLocalDateInput(start.toISOString())
        : toLocalDateTimeInput(start.toISOString()),
      endsLocal: allDay ? "" : toLocalDateTimeInput(end.toISOString()),
    };
  }
  return { startsLocal, endsLocal };
}

export function buildInitialEventFormState(m: CalendarModalState): CalendarEventFormState {
  if (m.event) {
    const ev = m.event;
    if (!ev.starts_at && m.defaultStartsAt) {
      const baseStart = new Date(m.defaultStartsAt);
      const baseEnd = new Date(baseStart.getTime() + 45 * 60 * 1000);
      const nextAllDay = ev.all_day || ev.event_type === "deadline";
      return {
        title: ev.title,
        eventType: ev.event_type,
        status: "scheduled",
        allDay: nextAllDay,
        startsLocal: nextAllDay
          ? toLocalDateInput(baseStart.toISOString())
          : toLocalDateTimeInput(baseStart.toISOString()),
        endsLocal: nextAllDay ? "" : toLocalDateTimeInput(baseEnd.toISOString()),
        location: ev.location ?? "",
        description: ev.description ?? "",
        candidateId: ev.candidate_profile_id != null ? String(ev.candidate_profile_id) : "",
        clientId: ev.client_id != null ? String(ev.client_id) : "",
        jobId: ev.job_id != null ? String(ev.job_id) : "",
      };
    }
    return {
      title: ev.title,
      eventType: ev.event_type,
      status: ev.status,
      allDay: ev.all_day,
      startsLocal: ev.starts_at
        ? ev.all_day
          ? toLocalDateInput(ev.starts_at)
          : toLocalDateTimeInput(ev.starts_at)
        : "",
      endsLocal: ev.ends_at
        ? ev.all_day
          ? toLocalDateInput(ev.ends_at)
          : toLocalDateTimeInput(ev.ends_at)
        : "",
      location: ev.location ?? "",
      description: ev.description ?? "",
      candidateId: ev.candidate_profile_id != null ? String(ev.candidate_profile_id) : "",
      clientId: ev.client_id != null ? String(ev.client_id) : "",
      jobId: ev.job_id != null ? String(ev.job_id) : "",
    };
  }

  const baseStart = m.defaultStartsAt
    ? new Date(m.defaultStartsAt)
    : getNextDefaultRange().start;
  const baseEnd = new Date(baseStart.getTime() + 45 * 60 * 1000);
  const nextEventType = m.defaultEventType ?? "interview";
  const nextAllDay = nextEventType === "deadline";

  return {
    title: m.candidateName ? `Interview: ${m.candidateName}` : "",
    eventType: nextEventType,
    status: "scheduled",
    allDay: nextAllDay,
    startsLocal: nextAllDay
      ? toLocalDateInput(baseStart.toISOString())
      : toLocalDateTimeInput(baseStart.toISOString()),
    endsLocal: nextAllDay ? "" : toLocalDateTimeInput(baseEnd.toISOString()),
    location: "",
    description: "",
    candidateId: m.candidateProfileId != null ? String(m.candidateProfileId) : "",
    clientId: m.clientId != null ? String(m.clientId) : "",
    jobId: m.jobId != null ? String(m.jobId) : "",
  };
}

export function filterAvailableClients(
  clients: Client[],
  eventType: CalendarEventType,
  candidateId: string,
  submittedClientIds: Set<string>,
  hasSubmissions: boolean
): Client[] {
  if (eventType === "interview" && candidateId && hasSubmissions) {
    return clients.filter((c) => submittedClientIds.has(c.id));
  }
  return clients;
}

export function filterAvailableJobs(
  jobs: Job[],
  eventType: CalendarEventType,
  candidateId: string,
  clientId: string,
  submittedJobIds: Set<string>,
  hasSubmissions: boolean
): Job[] {
  let list = jobs;
  if (eventType === "interview" && candidateId && hasSubmissions) {
    list = list.filter((j) => submittedJobIds.has(j.id));
  }
  if (clientId) {
    list = list.filter((j) => j.client_id === clientId);
  }
  return list;
}

export function validateAndBuildEventPayload(
  fields: CalendarEventFormState
):
  | { ok: true; payload: CalendarEventPayload; isUnscheduled: boolean }
  | { ok: false; error: string } {
  if (!fields.title.trim()) {
    return { ok: false, error: "Title is required." };
  }

  const isUnscheduled = fields.status === "unscheduled";
  let startsIso: string | null = null;
  let endsIso: string | null = null;

  if (!isUnscheduled) {
    if (!fields.startsLocal) {
      return { ok: false, error: "Start date/time is required." };
    }
    startsIso = localInputToIso(fields.startsLocal, fields.allDay);
    if (!startsIso) {
      return { ok: false, error: "Start date/time is invalid." };
    }
    endsIso = fields.endsLocal ? localInputToIso(fields.endsLocal, fields.allDay) : null;
    if (fields.endsLocal && !endsIso) {
      return { ok: false, error: "End date/time is invalid." };
    }
    if (endsIso && new Date(endsIso) < new Date(startsIso)) {
      return { ok: false, error: "End time cannot be before start time." };
    }
  }

  return {
    ok: true,
    isUnscheduled,
    payload: {
      title: fields.title.trim(),
      event_type: fields.eventType,
      status: fields.status,
      starts_at: startsIso,
      ends_at: endsIso,
      all_day: isUnscheduled ? false : fields.allDay,
      location: fields.location.trim() || null,
      description: fields.description.trim() || null,
      candidate_profile_id: fields.candidateId || null,
      job_id: fields.jobId || null,
      client_id: fields.clientId || null,
    },
  };
}
