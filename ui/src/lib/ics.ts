import { isTauri, type CalendarEventItem } from "./api.ts";
import { saveTextFile } from "./download.ts";
import { isSafeHttpUrl } from "./format.ts";

function parseValidDate(iso: string): Date | null {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? null : d;
}

function formatIcsUtc(d: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return (
    `${d.getUTCFullYear()}${pad(d.getUTCMonth() + 1)}${pad(d.getUTCDate())}` +
    `T${pad(d.getUTCHours())}${pad(d.getUTCMinutes())}${pad(d.getUTCSeconds())}Z`
  );
}

function formatIcsDate(d: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getUTCFullYear()}${pad(d.getUTCMonth() + 1)}${pad(d.getUTCDate())}`;
}

const textEncoder = new TextEncoder();

/**
 * Fold an iCalendar content line at 75 UTF-8 octets per RFC 5545 §3.1,
 * never splitting a multi-byte UTF-8 character across lines.
 */
function foldIcsLine(line: string): string {
  if (textEncoder.encode(line).length <= 75) return line;
  const parts: string[] = [];
  let current = "";
  let currentBytes = 0;
  let maxBytes = 75;

  for (const ch of line) {
    const chBytes = textEncoder.encode(ch).length;
    if (currentBytes + chBytes > maxBytes && current.length > 0) {
      parts.push(current);
      current = ` ${ch}`;
      currentBytes = 1 + chBytes;
      maxBytes = 75;
    } else {
      current += ch;
      currentBytes += chBytes;
    }
  }
  if (current.length > 0) {
    parts.push(current);
  }
  return parts.join("\r\n");
}

function escapeIcsText(text: string): string {
  return text
    .replace(/\\/g, "\\\\")
    .replace(/\r\n|\r|\n/g, "\\n")
    .replace(/,/g, "\\,")
    .replace(/;/g, "\\;");
}

function getEventDateRange(event: CalendarEventItem): { start: string; end: string } | null {
  if (!event.starts_at) return null;
  const startDate = parseValidDate(event.starts_at);
  if (!startDate) return null;
  if (event.all_day) {
    const start = formatIcsDate(startDate);
    const endDate = event.ends_at ? parseValidDate(event.ends_at) : new Date(startDate.getTime());
    if (!endDate) return null;
    endDate.setUTCDate(endDate.getUTCDate() + 1);
    return { start, end: formatIcsDate(endDate) };
  }
  const start = formatIcsUtc(startDate);
  const endDate = event.ends_at
    ? parseValidDate(event.ends_at)
    : new Date(startDate.getTime() + 45 * 60 * 1000);
  if (!endDate) return null;
  return { start, end: formatIcsUtc(endDate) };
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
  const range = getEventDateRange(event);
  if (!range) return [];
  const { start, end } = range;
  const lines = [
    "BEGIN:VEVENT",
    `UID:localats-event-${event.id}@localats.local`,
    `DTSTAMP:${formatIcsUtc(new Date())}`,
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
  if (!isSafeHttpUrl(url)) {
    throw new Error("Blocked unsafe external URL");
  }
  if (isTauri) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
    return;
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

async function triggerIcsDownload(content: string, filename: string): Promise<void> {
  await saveTextFile({
    contents: content,
    filename,
    mimeType: "text/calendar;charset=utf-8",
    tauriFilter: { name: "iCalendar", extensions: ["ics"] },
  });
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
  return `${lines.map(foldIcsLine).join("\r\n")}\r\n`;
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
  const range = getEventDateRange(event);
  if (!range) {
    throw new Error("Cannot export an unscheduled event to Google Calendar");
  }
  const { start, end } = range;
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
