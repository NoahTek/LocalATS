import test from "node:test";
import assert from "node:assert/strict";
import type { EventNote } from "../src/lib/api/types.ts";
import {
  getEventNoteCount,
  getMonthGridDays,
  selectPreviewNotes,
} from "../src/lib/calendar-utils.ts";

function makeNote(id: string, content: string, pinned = false): EventNote {
  return {
    id,
    calendar_event_id: "1",
    content,
    pinned,
    created_at: `2026-12-10T10:0${id}:00.000Z`,
  };
}

test("getMonthGridDays returns 28, 35, or 42 days matching Monday-start weeks", () => {
  // Feb 2021 starts on Monday and has 28 days => exactly 4 weeks (28 days)
  const feb2021 = getMonthGridDays(new Date(2021, 1, 15));
  assert.equal(feb2021.length, 28);
  assert.equal(feb2021[0].getDate(), 1);
  assert.equal(feb2021[27].getDate(), 28);

  // Dec 2026 starts on Tuesday and has 31 days => 5 weeks (35 days: Nov 30 - Jan 3)
  const dec2026 = getMonthGridDays(new Date(2026, 11, 1));
  assert.equal(dec2026.length, 35);
  assert.equal(dec2026[0].getMonth(), 10);
  assert.equal(dec2026[0].getDate(), 30);
  assert.equal(dec2026[34].getMonth(), 0);
  assert.equal(dec2026[34].getDate(), 3);

  // Aug 2026 starts on Saturday and has 31 days => 6 weeks (42 days)
  const aug2026 = getMonthGridDays(new Date(2026, 7, 10));
  assert.equal(aug2026.length, 42);
});

test("selectPreviewNotes returns pinned notes plus latest unpinned without duplication", () => {
  // Ordered pinned DESC, created_at DESC, id DESC (matching backend)
  const notes = [
    makeNote("5", "Pinned newest", true),
    makeNote("2", "Pinned older", true),
    makeNote("4", "Latest unpinned", false),
    makeNote("3", "Older unpinned", false),
    makeNote("1", "Oldest unpinned", false),
  ];

  const preview = selectPreviewNotes(notes);
  assert.deepEqual(
    preview.pinned.map((n) => n.id),
    ["5", "2"]
  );
  assert.equal(preview.latest?.id, "4");
  assert.equal(preview.hiddenCount, 2);

  // Only pinned notes
  const onlyPinned = selectPreviewNotes([makeNote("1", "Only pin", true)]);
  assert.equal(onlyPinned.pinned.length, 1);
  assert.equal(onlyPinned.latest, null);
  assert.equal(onlyPinned.hiddenCount, 0);

  // Empty
  const empty = selectPreviewNotes([]);
  assert.equal(empty.pinned.length, 0);
  assert.equal(empty.latest, null);
  assert.equal(empty.hiddenCount, 0);
});

test("getEventNoteCount prefers live cache over event projection", () => {
  assert.equal(getEventNoteCount({ id: "7", note_count: 3 }, {}), 3);
  assert.equal(
    getEventNoteCount({ id: "7", note_count: 3 }, { "7": [makeNote("1", "a")] }),
    1
  );
});
