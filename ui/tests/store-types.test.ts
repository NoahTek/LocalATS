import test from "node:test";
import assert from "node:assert/strict";
import {
  isSingleIngestableName,
  isSupportedResumeName,
  removeTabId,
  toAutoCommitItems,
  toEditablePreviewItems,
} from "../src/lib/store-types.ts";

test("resume filename predicates recognize supported formats", () => {
  assert.equal(isSupportedResumeName("CV.PDF"), true);
  assert.equal(isSupportedResumeName("batch.zip"), true);
  assert.equal(isSupportedResumeName("notes.txt"), false);

  assert.equal(isSingleIngestableName("resume.docx"), true);
  assert.equal(isSingleIngestableName("batch.zip"), false);
});

test("removeTabId removes target and picks adjacent active tab", () => {
  assert.deepEqual(removeTabId([1, 2, 3], 2, 2), { nextIds: [1, 3], nextActive: 3 });
  assert.deepEqual(removeTabId([1, 2], 2, 2), { nextIds: [1], nextActive: 1 });
  assert.deepEqual(removeTabId([1], 1, 1), { nextIds: [], nextActive: null });
  assert.deepEqual(removeTabId([1, 2, 3], 2, 1), { nextIds: [1, 3], nextActive: 1 });
  assert.deepEqual(removeTabId([1, 2], 99, 1), { nextIds: [1, 2], nextActive: 1 });
});

test("toEditablePreviewItems and toAutoCommitItems filter errors and normalize fields", () => {
  const editable = toEditablePreviewItems({
    items: [
      {
        id: "1",
        staged_path: "/tmp/1.pdf",
        file_name: "1.pdf",
        first_name: " Asha ",
        last_name: " Verma ",
        email: null,
        phone: null,
        linkedin_url: null,
        current_title: null,
        current_company: " Acme ",
        tags: " Rust, SQL ",
        raw_text: "hello",
        raw_text_len: 5,
        parse_method: "digital",
        status: "missing_email",
        duplicate_candidate_id: null,
        error_message: null,
      },
      {
        id: "2",
        staged_path: "/tmp/2.pdf",
        file_name: "2.pdf",
        first_name: "",
        last_name: "",
        email: null,
        phone: null,
        linkedin_url: null,
        current_title: null,
        current_company: null,
        tags: "",
        raw_text: "",
        raw_text_len: 0,
        parse_method: "digital",
        status: "error",
        duplicate_candidate_id: null,
        error_message: "unreadable",
      },
    ],
    errors: [],
  });

  assert.equal(editable[0].selected, true);
  assert.equal(editable[1].selected, false);

  const commit = toAutoCommitItems(editable);
  assert.equal(commit.length, 1);
  assert.equal(commit[0].first_name, "Asha");
  assert.equal(commit[0].last_name, "Verma");
  assert.equal(commit[0].email, null);
  assert.equal(commit[0].current_company, "Acme");
});
