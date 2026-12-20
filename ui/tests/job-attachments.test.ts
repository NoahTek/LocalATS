import test from "node:test";
import assert from "node:assert/strict";
import {
  isAllowedJdFileName,
  isInlinePreviewable,
} from "../src/lib/utils/jobAttachments.ts";

test("isAllowedJdFileName allows supported JD extensions case-insensitively", () => {
  for (const name of [
    "role.pdf",
    "ROLE.PDF",
    "spec.docx",
    "legacy.DOC",
    "notes.txt",
    "readme.MD",
    "diagram.png",
    "photo.JPG",
    "banner.jpeg",
    "hero.WebP",
  ]) {
    assert.equal(isAllowedJdFileName(name), true, `expected ${name} to be allowed`);
  }
});

test("isAllowedJdFileName rejects disallowed or missing extensions", () => {
  for (const name of [
    "malware.exe",
    "script.sh",
    "archive.zip",
    "no_extension",
    "trailing.",
    "",
  ]) {
    assert.equal(isAllowedJdFileName(name), false, `expected ${name} to be rejected`);
  }
});

test("isInlinePreviewable identifies previewable extensions case-insensitively", () => {
  for (const name of [
    "jd.pdf",
    "JD.PDF",
    "notes.txt",
    "summary.md",
    "chart.png",
    "photo.jpg",
    "pic.jpeg",
    "img.webp",
  ]) {
    assert.equal(isInlinePreviewable(name), true, `expected ${name} to be inline previewable`);
  }

  for (const name of ["role.docx", "legacy.doc", "archive.zip", "no_extension", ""]) {
    assert.equal(isInlinePreviewable(name), false, `expected ${name} not to be inline previewable`);
  }
});
