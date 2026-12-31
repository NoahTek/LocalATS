import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { registerHooks } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import type { AtsStoreContext } from "../src/lib/store/context.ts";
import type { CandidateDetails, CandidateProfile, Client, Job } from "../src/lib/api.ts";

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (
      (specifier.startsWith("./") || specifier.startsWith("../")) &&
      context.parentURL?.includes("/ui/src/") &&
      !/\.[a-zA-Z0-9]+$/.test(specifier)
    ) {
      const parentDir = path.dirname(fileURLToPath(context.parentURL));
      const base = path.resolve(parentDir, specifier);
      if (fs.existsSync(`${base}.ts`)) {
        return { url: pathToFileURL(`${base}.ts`).href, shortCircuit: true };
      }
      if (fs.existsSync(path.join(base, "index.ts"))) {
        return { url: pathToFileURL(path.join(base, "index.ts")).href, shortCircuit: true };
      }
    }
    return nextResolve(specifier, context);
  },
});

const {
  closeCalendarEventModal,
  closeCandidateModal,
  closeClientModal,
  closeJobModal,
  openCalendarEventModal,
  openCandidateEditModal,
  openCandidateModal,
  openClientModal,
  openJobModal,
} = await import("../src/lib/store/modals.ts");

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function makeProfile(id: string, firstName = "Ada"): CandidateProfile {
  return {
    id,
    first_name: firstName,
    last_name: "Lovelace",
    email: null,
    phone: null,
    linkedin_url: null,
    current_company: null,
    current_title: null,
    location: null,
    highest_education: null,
    educations_json: null,
    total_experience_years: null,
    experiences_json: null,
    additional_links_json: null,
    certifications_json: null,
    languages_json: null,
    source: "direct",
    tags: null,
    notes: null,
    status: "active",
    created_at: "",
    updated_at: "",
  } as unknown as CandidateProfile;
}

function makeCtx(overrides: Partial<AtsStoreContext> = {}): AtsStoreContext {
  const ctx: Partial<AtsStoreContext> = {
    candidateDetailsCache: {},
    talentPool: [],
    candidateModal: null,
    clientModal: null,
    jobModal: null,
    calendarModal: null,
    async runAction(_prefix, fn) {
      return await fn();
    },
    ...overrides,
  };
  return ctx as AtsStoreContext;
}

test("openCandidateModal and closeCandidateModal manage candidateModal state", () => {
  const ctx = makeCtx();
  const profile = makeProfile("c-1");

  openCandidateModal(ctx);
  assert.deepEqual(ctx.candidateModal, { candidate: undefined });

  openCandidateModal(ctx, profile);
  assert.deepEqual(ctx.candidateModal, { candidate: profile });

  closeCandidateModal(ctx);
  assert.equal(ctx.candidateModal, null);
});

test("openCandidateEditModal uses candidateDetailsCache without fetching", async () => {
  const profile = makeProfile("c-cached", "Cached");
  const details = { profile, resumes: [], applications: [], notes: [] } as unknown as CandidateDetails;
  const ctx = makeCtx({ candidateDetailsCache: { "c-cached": details } });

  let fetched = false;
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    fetched = true;
    return jsonResponse(null);
  }) as typeof fetch;

  await openCandidateEditModal(ctx, "c-cached");
  assert.equal(fetched, false);
  assert.deepEqual(ctx.candidateModal, { candidate: profile });
});

test("openCandidateEditModal falls back to talentPool without fetching", async () => {
  const profile = makeProfile("c-pool", "Pooled");
  const ctx = makeCtx({ talentPool: [profile as never] });

  let fetched = false;
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    fetched = true;
    return jsonResponse(null);
  }) as typeof fetch;

  await openCandidateEditModal(ctx, "c-pool");
  assert.equal(fetched, false);
  assert.deepEqual(ctx.candidateModal, { candidate: profile });
});

test("openCandidateEditModal fetches uncached candidate, caches details, and opens modal", async () => {
  const profile = makeProfile("c-remote", "Remote");
  const details = { profile, resumes: [], applications: [], notes: [] } as unknown as CandidateDetails;
  const ctx = makeCtx();

  let fetchCount = 0;
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    fetchCount++;
    return jsonResponse(details);
  }) as typeof fetch;

  await openCandidateEditModal(ctx, "c-remote");
  assert.equal(fetchCount, 1);
  assert.deepEqual(ctx.candidateDetailsCache["c-remote"], details);
  assert.deepEqual(ctx.candidateModal, { candidate: profile });
});

test("openCandidateEditModal leaves candidateModal closed when API returns null", async () => {
  const ctx = makeCtx();

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () =>
    jsonResponse(null)) as typeof fetch;

  await openCandidateEditModal(ctx, "c-missing");
  assert.equal(ctx.candidateModal, null);
  assert.equal("c-missing" in ctx.candidateDetailsCache, false);
});

test("client, job, and calendar modal open/close helpers update state as expected", () => {
  const ctx = makeCtx();
  const client = { id: "cl-1", name: "Acme" } as unknown as Client;
  const job = { id: "j-1", title: "Staff Engineer" } as unknown as Job;

  openClientModal(ctx);
  assert.deepEqual(ctx.clientModal, { client: undefined });
  openClientModal(ctx, client);
  assert.deepEqual(ctx.clientModal, { client });
  closeClientModal(ctx);
  assert.equal(ctx.clientModal, null);

  openJobModal(ctx);
  assert.deepEqual(ctx.jobModal, {});
  openJobModal(ctx, { job, defaultClientId: "cl-1" });
  assert.deepEqual(ctx.jobModal, { job, defaultClientId: "cl-1" });
  closeJobModal(ctx);
  assert.equal(ctx.jobModal, null);

  openCalendarEventModal(ctx);
  assert.deepEqual(ctx.calendarModal, {});
  openCalendarEventModal(ctx, { defaultDate: "2026-01-15" } as never);
  assert.deepEqual(ctx.calendarModal, { defaultDate: "2026-01-15" });
  closeCalendarEventModal(ctx);
  assert.equal(ctx.calendarModal, null);
});
