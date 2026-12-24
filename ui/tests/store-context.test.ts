import test from "node:test";
import assert from "node:assert/strict";
import type { CandidateProfile } from "../src/lib/api/types.ts";
import {
  isCurrentRequest,
  nextRequestId,
  toUpdateCandidateProfile,
} from "../src/lib/store/context.ts";

function makeCandidateProfile(): CandidateProfile {
  return {
    id: "42",
    first_name: "Ada",
    last_name: "Lovelace",
    email: "ada@example.com",
    phone: "+1-555-0100",
    linkedin_url: "https://linkedin.com/in/ada",
    current_company: "Analytical Engines",
    current_title: "Principal Mathematician",
    location: "London",
    highest_education: "PhD Mathematics",
    educations_json: JSON.stringify([{ school: "University of London", degree: "PhD" }]),
    total_experience_years: 8,
    experiences_json: JSON.stringify([{ company: "Analytical Engines", title: "Lead" }]),
    additional_links_json: JSON.stringify(["https://github.com/ada"]),
    certifications_json: JSON.stringify(["Fellow"]),
    languages_json: JSON.stringify(["English", "French"]),
    source: "Referral",
    tags: "math,rust",
    notes: "Strong systems background",
    status: "screening",
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-02T00:00:00Z",
  };
}

test("toUpdateCandidateProfile preserves all structured CV fields and status", () => {
  const existing = makeCandidateProfile();
  const payload = toUpdateCandidateProfile(existing);

  assert.deepEqual(payload, {
    first_name: "Ada",
    last_name: "Lovelace",
    email: "ada@example.com",
    phone: "+1-555-0100",
    linkedin_url: "https://linkedin.com/in/ada",
    current_company: "Analytical Engines",
    current_title: "Principal Mathematician",
    location: "London",
    highest_education: "PhD Mathematics",
    educations_json: existing.educations_json,
    total_experience_years: 8,
    experiences_json: existing.experiences_json,
    additional_links_json: existing.additional_links_json,
    certifications_json: existing.certifications_json,
    languages_json: existing.languages_json,
    source: "Referral",
    tags: "math,rust",
    notes: "Strong systems background",
    status: "screening",
  });
  assert.equal("id" in payload, false);
  assert.equal("created_at" in payload, false);
  assert.equal("updated_at" in payload, false);
});

test("toUpdateCandidateProfile applies explicit overrides including null while ignoring undefined", () => {
  const existing = makeCandidateProfile();
  const payload = toUpdateCandidateProfile(existing, {
    status: "interview",
    notes: null,
    first_name: undefined,
  });

  assert.equal(payload.status, "interview");
  assert.equal(payload.notes, null);
  assert.equal(payload.first_name, "Ada");
  assert.equal(payload.educations_json, existing.educations_json);
  assert.equal(payload.experiences_json, existing.experiences_json);
  assert.equal(payload.certifications_json, existing.certifications_json);
  assert.equal(payload.languages_json, existing.languages_json);
});

test("nextRequestId and isCurrentRequest enforce monotonic race guards per context and key", () => {
  const ctxA = {};
  const ctxB = {};

  assert.equal(isCurrentRequest(ctxA, "jobs", 1), false);

  const r1 = nextRequestId(ctxA, "jobs");
  assert.equal(r1, 1);
  assert.equal(isCurrentRequest(ctxA, "jobs", r1), true);

  const r2 = nextRequestId(ctxA, "jobs");
  assert.equal(r2, 2);
  assert.equal(isCurrentRequest(ctxA, "jobs", r1), false);
  assert.equal(isCurrentRequest(ctxA, "jobs", r2), true);

  // Separate key on same context is independent
  const board1 = nextRequestId(ctxA, "board");
  assert.equal(board1, 1);
  assert.equal(isCurrentRequest(ctxA, "board", board1), true);
  assert.equal(isCurrentRequest(ctxA, "jobs", r2), true);

  // Separate context with same key is independent
  const other1 = nextRequestId(ctxB, "jobs");
  assert.equal(other1, 1);
  assert.equal(isCurrentRequest(ctxB, "jobs", other1), true);
  assert.equal(isCurrentRequest(ctxA, "jobs", r2), true);
});
