import test from "node:test";
import assert from "node:assert/strict";
import {
  employmentLabel,
  formatSalary,
  formatSize,
  jobStatusBadgeClass,
  parseTags,
} from "../src/lib/format.ts";

test("formatSalary formats INR lakhs and non-INR currencies", () => {
  assert.equal(formatSalary(null, null, "INR"), "Competitive");
  assert.equal(formatSalary(1500000, 2500000, "INR"), "₹15L - ₹25L");
  assert.equal(formatSalary(1250000, null, "INR"), "₹12.5L+");
  assert.equal(formatSalary(null, 1800000, "INR"), "Up to ₹18L");
  assert.equal(
    formatSalary(120000, 150000, "USD"),
    `USD ${(120000).toLocaleString()} - ${(150000).toLocaleString()}`
  );
});

test("parseTags trims, filters empty items, and respects optional limit", () => {
  assert.deepEqual(parseTags(null), []);
  assert.deepEqual(parseTags(" Rust, , Svelte , Tauri "), ["Rust", "Svelte", "Tauri"]);
  assert.deepEqual(parseTags("Rust, Svelte, Tauri, SQLite", 2), ["Rust", "Svelte"]);
});

test("employmentLabel, jobStatusBadgeClass, and formatSize return expected strings", () => {
  assert.equal(employmentLabel("full_time"), "Full-time");
  assert.equal(employmentLabel("contract"), "Contract");
  assert.equal(jobStatusBadgeClass("open"), "bg-surface-0 text-blue");
  assert.equal(jobStatusBadgeClass("closed"), "bg-red/15 text-red");
  assert.equal(formatSize(512), "512 B");
  assert.equal(formatSize(2048), "2 KB");
});
