import { isTauri, type CalendarEventItem } from "./api";

function formatIcsUtc(iso: string): string {
  const d = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, "0");
  return (
    `${d.getUTCFullYear()}${pad(d.getUTCMonth() + 1)}${pad(d.getUTCDate())}` +
    `T${pad(d.getUTCHours())}${pad(d.getUTCMinutes())}${pad(d.getUTCSeconds())}Z`
  );
}

function formatIcsDate(iso: string): string {
  const d = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}`;
}

function escapeIcsText(text: string): string {
  return text
    .replace(/\\/g, "\\\\")
    .replace(/\r?\n/g, "\\n")
    .replace(/,/g, "\\,")
    .replace(/;/g, "\\;");
}

function getEventDateRange(event: CalendarEventItem): { start: string; end: string } {
  if (event.all_day) {
    const start = formatIcsDate(event.starts_at);
    const endDate = event.ends_at ? new Date(event.ends_at) : new Date(event.starts_at);
    endDate.setDate(endDate.getDate() + 1);
    return { start, end: formatIcsDate(endDate.toISOString()) };
  }
  const start = formatIcsUtc(event.starts_at);
  const endIso =
    event.ends_at ?? new Date(new Date(event.starts_at).getTime() + 45 * 60 * 1000).toISOString();
  return { start, end: formatIcsUtc(endIso) };
}

function buildEventDescription(event: CalendarEventItem): string {
  const descParts: string[] = [];
  if (event.candidate_name) descParts.push(`Candidate: ${event.candidate_name}`);
  if (event.job_title) descParts.push(`Job: ${event.job_title}`);
  if (event.client_name) descParts.push(`Client: ${event.client_name}`);
  if (event.description) descParts.push("", event.description);
  return descParts.join("\n");
}

function buildVEventLines(event: CalendarEventItem): string[] {
  const { start, end } = getEventDateRange(event);
  const lines = [
    "BEGIN:VEVENT",
    `UID:localats-event-${event.id}@localats.local`,
    `DTSTAMP:${formatIcsUtc(new Date().toISOString())}`,
    ...(event.all_day
      ? [`DTSTART;VALUE=DATE:${start}`, `DTEND;VALUE=DATE:${end}`]
      : [`DTSTART:${start}`, `DTEND:${end}`]),
    `SUMMARY:${escapeIcsText(event.title)}`,
  ];

  if (event.location) {
    lines.push(`LOCATION:${escapeIcsText(event.location)}`);
  }

  const description = buildEventDescription(event);
  if (description) {
    lines.push(`DESCRIPTION:${escapeIcsText(description)}`);
  }

  lines.push("END:VEVENT");
  return lines;
}

export async function openExternalUrl(url: string): Promise<void> {
  if (isTauri) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
    return;
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

async function triggerIcsDownload(content: string, filename: string): Promise<void> {
  if (isTauri) {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const { invoke } = await import("@tauri-apps/api/core");
    const path = await save({
      defaultPath: filename,
      filters: [{ name: "iCalendar", extensions: ["ics"] }],
    });
    if (!path) return;
    await invoke("save_text_file", { path, contents: content });
    return;
  }

  const blob = new Blob([content], { type: "text/calendar;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

export function buildCalendarEventsIcs(events: CalendarEventItem[]): string {
  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//LocalATS//Calendar//EN",
    "CALSCALE:GREGORIAN",
    ...events.flatMap(buildVEventLines),
    "END:VCALENDAR",
  ];
  return lines.join("\r\n");
}

export function buildCalendarEventIcs(event: CalendarEventItem): string {
  return buildCalendarEventsIcs([event]);
}

export async function downloadCalendarEventsIcs(
  events: CalendarEventItem[],
  filename = "localats-events.ics",
): Promise<void> {
  if (events.length === 0) return;
  await triggerIcsDownload(buildCalendarEventsIcs(events), filename);
}

export async function downloadCalendarEventIcs(event: CalendarEventItem): Promise<void> {
  const slug = event.title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 48);
  await triggerIcsDownload(buildCalendarEventIcs(event), `${slug || "localats-event"}.ics`);
}

export function buildGoogleCalendarUrl(event: CalendarEventItem): string {
  const { start, end } = getEventDateRange(event);
  const params = new URLSearchParams({
    action: "TEMPLATE",
    text: event.title,
    dates: `${start}/${end}`,
  });
  if (event.location) {
    params.set("location", event.location);
  }
  const details = buildEventDescription(event);
  if (details) {
    params.set("details", details);
  }
  return `https://calendar.google.com/calendar/render?${params.toString()}`;
}
