import test from "node:test";
import assert from "node:assert/strict";
import type { CalendarEventItem } from "../src/lib/api.ts";
import { buildCalendarEventIcs } from "../src/lib/ics.ts";

function makeEvent(overrides: Partial<CalendarEventItem> = {}): CalendarEventItem {
  return {
    id: "42",
    title: "Technical Interview",
    event_type: "interview",
    starts_at: "2026-12-10T10:00:00.000Z",
    ends_at: "2026-12-10T11:00:00.000Z",
    all_day: false,
    location: "Google Meet",
    description: "System design round",
    candidate_profile_id: "1",
    job_id: "2",
    client_id: "3",
    status: "scheduled",
    candidate_name: "Ada Lovelace",
    job_title: "Staff Rust Engineer",
    client_name: "Acme Corp",
    note_count: 0,
    created_at: "2026-12-01T00:00:00.000Z",
    updated_at: "2026-12-01T00:00:00.000Z",
    ...overrides,
  };
}

test("buildCalendarEventIcs formats timed event with explicit and default end times", () => {
  const explicit = buildCalendarEventIcs(makeEvent());
  assert.match(explicit, /^BEGIN:VCALENDAR\r\n/);
  assert.match(explicit, /\r\nUID:localats-event-42@localats\.local\r\n/);
  assert.match(explicit, /\r\nDTSTART:20261210T100000Z\r\n/);
  assert.match(explicit, /\r\nDTEND:20261210T110000Z\r\n/);
  assert.match(explicit, /\r\nSUMMARY:Technical Interview\r\n/);
  assert.match(explicit, /\r\nLOCATION:Google Meet\r\n/);
  assert.match(explicit, /\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n$/);

  const defaultEnd = buildCalendarEventIcs(makeEvent({ ends_at: null }));
  assert.match(defaultEnd, /\r\nDTEND:20261210T104500Z\r\n/);
});

test("buildCalendarEventIcs formats all-day events with VALUE=DATE and exclusive end date", () => {
  const ics = buildCalendarEventIcs(
    makeEvent({
      all_day: true,
      starts_at: "2026-12-10T00:00:00.000Z",
      ends_at: null,
      location: null,
      description: null,
      candidate_name: null,
      job_title: null,
      client_name: null,
    })
  );
  assert.match(ics, /\r\nDTSTART;VALUE=DATE:20261210\r\n/);
  assert.match(ics, /\r\nDTEND;VALUE=DATE:20261211\r\n/);
  assert.doesNotMatch(ics, /LOCATION:/);
  assert.doesNotMatch(ics, /DESCRIPTION:/);
});

test("buildCalendarEventIcs escapes special ICS characters and newlines", () => {
  const ics = buildCalendarEventIcs(
    makeEvent({
      title: "Sync; Q4, Prep\\Review",
      location: "Room A, Floor 2; HQ",
      description: "Line 1\nLine 2; comma, slash\\",
    })
  );
  assert.match(ics, /\r\nSUMMARY:Sync\\; Q4\\, Prep\\\\Review\r\n/);
  assert.match(ics, /\r\nLOCATION:Room A\\, Floor 2\\; HQ\r\n/);
  const unfolded = ics.replace(/\r\n /g, "");
  assert.match(
    unfolded,
    /\r\nDESCRIPTION:Candidate: Ada Lovelace\\nJob: Staff Rust Engineer\\nClient: Acme Corp\\n\\nLine 1\\nLine 2\\; comma\\, slash\\\\\r\n/
  );
});

test("buildCalendarEventIcs folds lines at 75 UTF-8 octets without splitting multibyte chars", () => {
  const ics = buildCalendarEventIcs(
    makeEvent({
      description: "é".repeat(50),
    })
  );
  const lines = ics.split("\r\n");
  for (const line of lines) {
    assert.ok(
      Buffer.byteLength(line, "utf8") <= 75,
      `Line exceeds 75 octets (${Buffer.byteLength(line, "utf8")}): ${line}`
    );
  }
  const unfolded = ics.replace(/\r\n /g, "");
  assert.match(unfolded, new RegExp(`DESCRIPTION:.*${"é".repeat(50)}\r\n`));
});

test("buildCalendarEventIcs escapes bare CR and CRLF newlines", () => {
  const ics = buildCalendarEventIcs(
    makeEvent({
      title: "Line1\rLine2\r\nLine3",
      description: "A\rB\r\nC\nD",
    })
  );
  const unfolded = ics.replace(/\r\n /g, "");
  assert.match(unfolded, /\r\nSUMMARY:Line1\\nLine2\\nLine3\r\n/);
  assert.match(unfolded, /\r\nDESCRIPTION:.*A\\nB\\nC\\nD\r\n/);
});

test("buildCalendarEventIcs skips events with invalid dates", () => {
  const invalidStart = buildCalendarEventIcs(makeEvent({ starts_at: "not-a-date" }));
  assert.doesNotMatch(invalidStart, /BEGIN:VEVENT/);

  const invalidEnd = buildCalendarEventIcs(makeEvent({ ends_at: "invalid-end" }));
  assert.doesNotMatch(invalidEnd, /BEGIN:VEVENT/);

  const invalidAllDay = buildCalendarEventIcs(
    makeEvent({ all_day: true, starts_at: "bad-date" })
  );
  assert.doesNotMatch(invalidAllDay, /BEGIN:VEVENT/);
});
