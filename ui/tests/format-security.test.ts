import test from "node:test";
import assert from "node:assert/strict";
import { isSafeHttpUrl } from "../src/lib/format.ts";

// Mirrors the formula neutralization logic in src/lib/csv-export.ts
function csvEscape(value: string | number | null | undefined): string {
  const raw = value === null || value === undefined ? "" : String(value);
  const str =
    /^[=+\-@\t\r]/.test(raw) || /^[=+\-@]/.test(raw.trimStart()) ? `'${raw}` : raw;
  if (/[",\r\n]/.test(str)) {
    return `"${str.replace(/"/g, '""')}"`;
  }
  return str;
}

test("isSafeHttpUrl accepts http and https URLs", () => {
  assert.equal(isSafeHttpUrl("https://example.com"), true);
  assert.equal(isSafeHttpUrl("http://localhost:5173/path?q=1"), true);
  assert.equal(isSafeHttpUrl("  https://linkedin.com/in/user  "), true);
});

test("isSafeHttpUrl rejects unsafe, malformed, and empty URLs", () => {
  assert.equal(isSafeHttpUrl("javascript:alert(1)"), false);
  assert.equal(isSafeHttpUrl("data:text/html,<script>alert(1)</script>"), false);
  assert.equal(isSafeHttpUrl("file:///etc/passwd"), false);
  assert.equal(isSafeHttpUrl("ftp://example.com/file"), false);
  assert.equal(isSafeHttpUrl("not a url"), false);
  assert.equal(isSafeHttpUrl(""), false);
  assert.equal(isSafeHttpUrl("   "), false);
  assert.equal(isSafeHttpUrl(null), false);
  assert.equal(isSafeHttpUrl(undefined), false);
});

test("csvEscape neutralizes formula injection prefixes", () => {
  assert.equal(csvEscape("=SUM(A1:A2)"), "'=SUM(A1:A2)");
  assert.equal(csvEscape("+1234567890"), "'+1234567890");
  assert.equal(csvEscape("-1+1"), "'-1+1");
  assert.equal(csvEscape("@cmd"), "'@cmd");
  assert.equal(csvEscape("\t=1+1"), "'\t=1+1");
  assert.equal(csvEscape("\r=1+1"), "\"'\r=1+1\"");
  assert.equal(csvEscape("  =1+1"), "'  =1+1");
});

test("csvEscape handles quoting, commas, quotes, and empty values", () => {
  assert.equal(csvEscape(null), "");
  assert.equal(csvEscape(undefined), "");
  assert.equal(csvEscape(42), "42");
  assert.equal(csvEscape("Jane, Doe"), '"Jane, Doe"');
  assert.equal(csvEscape('She said "hi"'), '"She said ""hi"""');
  assert.equal(csvEscape("Normal text"), "Normal text");
});
