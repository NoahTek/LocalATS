import type { CalendarEventItem } from "./api";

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

export function buildCalendarEventIcs(event: CalendarEventItem): string {
  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//LocalATS//Calendar//EN",
    "CALSCALE:GREGORIAN",
    "BEGIN:VEVENT",
    `UID:localats-event-${event.id}@localats.local`,
    `DTSTAMP:${formatIcsUtc(new Date().toISOString())}`,
  ];

  if (event.all_day) {
    const startStr = formatIcsDate(event.starts_at);
    const endDate = event.ends_at ? new Date(event.ends_at) : new Date(event.starts_at);
    endDate.setDate(endDate.getDate() + 1);
    lines.push(`DTSTART;VALUE=DATE:${startStr}`);
    lines.push(`DTEND;VALUE=DATE:${formatIcsDate(endDate.toISOString())}`);
  } else {
    lines.push(`DTSTART:${formatIcsUtc(event.starts_at)}`);
    const endIso =
      event.ends_at ?? new Date(new Date(event.starts_at).getTime() + 45 * 60 * 1000).toISOString();
    lines.push(`DTEND:${formatIcsUtc(endIso)}`);
  }

  lines.push(`SUMMARY:${escapeIcsText(event.title)}`);
  if (event.location) {
    lines.push(`LOCATION:${escapeIcsText(event.location)}`);
  }

  const descParts: string[] = [];
  if (event.candidate_name) descParts.push(`Candidate: ${event.candidate_name}`);
  if (event.job_title) descParts.push(`Job: ${event.job_title}`);
  if (event.client_name) descParts.push(`Client: ${event.client_name}`);
  if (event.description) descParts.push("", event.description);
  if (descParts.length > 0) {
    lines.push(`DESCRIPTION:${escapeIcsText(descParts.join("\n"))}`);
  }

  lines.push("END:VEVENT", "END:VCALENDAR");
  return lines.join("\r\n");
}

export function downloadCalendarEventIcs(event: CalendarEventItem): void {
  const content = buildCalendarEventIcs(event);
  const blob = new Blob([content], { type: "text/calendar;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const slug = event.title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 48);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${slug || "localats-event"}.ics`;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}
