import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { registerHooks } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import type { AtsStoreContext } from "../src/lib/store/context.ts";
import type { CalendarEventItem, CandidateDetails, Job } from "../src/lib/api.ts";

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
  closeAllTabs,
  closeCandidateTab,
  closeClientTab,
  closeEventTab,
  closeJobTab,
  openCandidateTab,
  openClientTab,
  openEventTab,
  openJobTab,
} = await import("../src/lib/store/tabs.ts");

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function makeCtx(overrides: Partial<AtsStoreContext> = {}): AtsStoreContext {
  const ctx: Partial<AtsStoreContext> = {
    inspectorEntity: "talent",
    inspectorTab: "cv",
    inspectorCollapsed: true,
    inspectorMaximized: false,
    pendingFocusNote: false,
    openTalentIds: [],
    openJobIds: [],
    openClientIds: [],
    openEventIds: [],
    selectedCandidateId: null,
    inspectedJobId: null,
    inspectedClientId: null,
    inspectedEventId: null,
    candidateDetailsCache: {},
    allJobsCache: {},
    jobBoardsCache: {},
    jobNotesCache: {},
    jobAttachmentsCache: {},
    clientJobsCache: {},
    clientNotesCache: {},
    eventCache: {},
    eventNotesCache: {},
    async runAction(_prefix, fn) {
      return await fn();
    },
    ...overrides,
  };
  return ctx as AtsStoreContext;
}

function makeCandidateDetails(id: string, firstName: string): CandidateDetails {
  return {
    profile: {
      id,
      first_name: firstName,
      last_name: "Test",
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
    },
    resumes: [],
    applications: [],
    notes: [],
  } as unknown as CandidateDetails;
}

function makeJob(id: string, clientId = "cl-1"): Job {
  return {
    id,
    client_id: clientId,
    title: `Job ${id}`,
    department: null,
    location: null,
    employment_type: "full_time",
    status: "open",
    salary_min: null,
    salary_max: null,
    currency: "INR",
    fee_percentage: null,
    description: null,
    created_at: "",
    updated_at: "",
  } as unknown as Job;
}

function makeEvent(id: string): CalendarEventItem {
  return {
    id,
    title: `Event ${id}`,
    event_type: "interview",
    status: "scheduled",
    starts_at: "2026-01-10T10:00:00.000Z",
    ends_at: "2026-01-10T11:00:00.000Z",
    all_day: false,
    location: null,
    notes: null,
    candidate_profile_id: null,
    job_id: null,
    client_id: null,
    created_at: "",
    updated_at: "",
  } as unknown as CalendarEventItem;
}

test("openCandidateTab adds id, selects, expands inspector, and caches details", async () => {
  const ctx = makeCtx({ inspectorEntity: "job", inspectorCollapsed: true });
  const details = makeCandidateDetails("c-1", "Ada");

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () =>
    jsonResponse(details)) as typeof fetch;

  await openCandidateTab(ctx, "c-1");

  assert.deepEqual(ctx.openTalentIds, ["c-1"]);
  assert.equal(ctx.selectedCandidateId, "c-1");
  assert.equal(ctx.inspectorEntity, "talent");
  assert.equal(ctx.inspectorCollapsed, false);
  assert.deepEqual(ctx.candidateDetailsCache["c-1"], details);

  // Re-opening does not duplicate id
  await openCandidateTab(ctx, "c-1");
  assert.deepEqual(ctx.openTalentIds, ["c-1"]);
});

test("openCandidateTab respects focus=false, expand=false, and focusNote=true", async () => {
  const ctx = makeCtx({
    inspectorEntity: "job",
    inspectorCollapsed: true,
    inspectorTab: "cv",
  });

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () =>
    jsonResponse(makeCandidateDetails("c-2", "Grace"))) as typeof fetch;

  await openCandidateTab(ctx, "c-2", { focus: false, expand: false, focusNote: true });

  assert.equal(ctx.inspectorEntity, "job");
  assert.equal(ctx.inspectorCollapsed, true);
  assert.equal(ctx.inspectorTab, "summary");
  assert.equal(ctx.pendingFocusNote, true);
});

test("openCandidateTab ignores stale out-of-order response and closed tab", async () => {
  const ctx = makeCtx();
  const deferred: Array<(res: Response) => void> = [];

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (() =>
    new Promise<Response>((resolve) => {
      deferred.push(resolve);
    })) as typeof fetch;

  const first = openCandidateTab(ctx, "c-1");
  const second = openCandidateTab(ctx, "c-1");

  // Resolve newer request first
  deferred[1](jsonResponse(makeCandidateDetails("c-1", "Fresh")));
  await second;
  assert.equal(ctx.candidateDetailsCache["c-1"]?.profile.first_name, "Fresh");

  // Resolving stale first request must not overwrite Fresh
  deferred[0](jsonResponse(makeCandidateDetails("c-1", "Stale")));
  await first;
  assert.equal(ctx.candidateDetailsCache["c-1"]?.profile.first_name, "Fresh");

  // Closing while in-flight must not repopulate cache
  const third = openCandidateTab(ctx, "c-2");
  closeCandidateTab(ctx, "c-2");
  deferred[2](jsonResponse(makeCandidateDetails("c-2", "Closed")));
  await third;
  assert.equal("c-2" in ctx.candidateDetailsCache, false);
});

test("closeCandidateTab picks adjacent active, omits cache, and falls back or collapses inspector", () => {
  const ctx = makeCtx({
    inspectorEntity: "talent",
    inspectorCollapsed: false,
    inspectorMaximized: true,
    openTalentIds: ["c-1", "c-2"],
    selectedCandidateId: "c-2",
    candidateDetailsCache: {
      "c-1": makeCandidateDetails("c-1", "Ada"),
      "c-2": makeCandidateDetails("c-2", "Grace"),
    },
    openJobIds: ["j-1"],
  });

  closeCandidateTab(ctx, "c-2");
  assert.deepEqual(ctx.openTalentIds, ["c-1"]);
  assert.equal(ctx.selectedCandidateId, "c-1");
  assert.equal("c-2" in ctx.candidateDetailsCache, false);
  assert.equal(ctx.inspectorEntity, "talent");

  // Closing last talent tab falls back to job entity
  closeCandidateTab(ctx, "c-1");
  assert.deepEqual(ctx.openTalentIds, []);
  assert.equal(ctx.selectedCandidateId, null);
  assert.equal(ctx.inspectorEntity, "job");
  assert.equal(ctx.inspectorCollapsed, false);

  // When no tabs remain anywhere, collapse and unmaximize
  closeJobTab(ctx, "j-1");
  assert.equal(ctx.inspectorCollapsed, true);
  assert.equal(ctx.inspectorMaximized, false);
});

test("openJobTab populates allJobsCache including archived fallback and caches board/notes/attachments", async () => {
  const ctx = makeCtx();
  const archivedJob = makeJob("j-arch");
  const calledUrls: string[] = [];

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (input: RequestInfo | URL) => {
    const url = String(input);
    calledUrls.push(url);
    if (url === "/api/jobs") return jsonResponse([makeJob("j-active")]);
    if (url === "/api/jobs/archived") return jsonResponse([archivedJob]);
    if (url.includes("/board")) return jsonResponse({ stages: [], cards: [] });
    if (url.includes("/notes")) return jsonResponse([{ id: "n-1", content: "note" }]);
    if (url.includes("/attachments")) return jsonResponse([{ id: "a-1", file_name: "jd.pdf" }]);
    return jsonResponse({}, 404);
  }) as typeof fetch;

  await openJobTab(ctx, "j-arch");

  assert.deepEqual(ctx.openJobIds, ["j-arch"]);
  assert.equal(ctx.inspectedJobId, "j-arch");
  assert.equal(ctx.inspectorEntity, "job");
  assert.equal(ctx.inspectorCollapsed, false);
  assert.ok(ctx.allJobsCache["j-active"]);
  assert.ok(ctx.allJobsCache["j-arch"]);
  assert.deepEqual(ctx.jobBoardsCache["j-arch"], { stages: [], cards: [] });
  assert.equal(ctx.jobNotesCache["j-arch"].length, 1);
  assert.equal(ctx.jobAttachmentsCache["j-arch"].length, 1);
  assert.ok(calledUrls.includes("/api/jobs/archived"));
});

test("openJobTab skips allJobs fetch when job is already cached and closeJobTab cleans caches", async () => {
  const ctx = makeCtx({ allJobsCache: { "j-1": makeJob("j-1") } });
  const calledUrls: string[] = [];

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (input: RequestInfo | URL) => {
    const url = String(input);
    calledUrls.push(url);
    if (url.includes("/board")) return jsonResponse({ stages: [], cards: [] });
    return jsonResponse([]);
  }) as typeof fetch;

  await openJobTab(ctx, "j-1");
  assert.equal(calledUrls.includes("/api/jobs"), false);

  closeJobTab(ctx, "j-1");
  assert.deepEqual(ctx.openJobIds, []);
  assert.equal(ctx.inspectedJobId, null);
  assert.equal("j-1" in ctx.jobBoardsCache, false);
  assert.equal("j-1" in ctx.jobNotesCache, false);
  assert.equal("j-1" in ctx.jobAttachmentsCache, false);
  assert.equal(ctx.inspectorCollapsed, true);
});

test("openClientTab fetches jobs and notes, ignores closed tab in-flight, and closeClientTab cleans caches", async () => {
  const ctx = makeCtx();

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.includes("/notes")) return jsonResponse([{ id: "cn-1", content: "hi" }]);
    return jsonResponse([makeJob("j-1", "cl-1")]);
  }) as typeof fetch;

  await openClientTab(ctx, "cl-1");
  assert.deepEqual(ctx.openClientIds, ["cl-1"]);
  assert.equal(ctx.inspectedClientId, "cl-1");
  assert.equal(ctx.inspectorEntity, "client");
  assert.equal(ctx.clientJobsCache["cl-1"].length, 1);
  assert.equal(ctx.clientNotesCache["cl-1"].length, 1);

  closeClientTab(ctx, "cl-1");
  assert.deepEqual(ctx.openClientIds, []);
  assert.equal(ctx.inspectedClientId, null);
  assert.equal("cl-1" in ctx.clientJobsCache, false);
  assert.equal("cl-1" in ctx.clientNotesCache, false);
});

test("openEventTab caches event, fetches notes, skips cache if closed in-flight, and closeEventTab cleans caches", async () => {
  const ctx = makeCtx();
  const ev = makeEvent("ev-1");
  let resolveNotes!: (res: Response) => void;

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (() =>
    new Promise<Response>((resolve) => {
      resolveNotes = resolve;
    })) as typeof fetch;

  openEventTab(ctx, ev);
  assert.deepEqual(ctx.openEventIds, ["ev-1"]);
  assert.equal(ctx.inspectedEventId, "ev-1");
  assert.equal(ctx.inspectorEntity, "event");
  assert.equal(ctx.inspectorCollapsed, false);
  assert.deepEqual(ctx.eventCache["ev-1"], ev);

  closeEventTab(ctx, "ev-1");
  assert.deepEqual(ctx.openEventIds, []);
  assert.equal("ev-1" in ctx.eventCache, false);
  assert.equal("ev-1" in ctx.eventNotesCache, false);

  resolveNotes(jsonResponse([{ id: "en-1", content: "late" }]));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal("ev-1" in ctx.eventNotesCache, false);
});

test("closeAllTabs clears only the targeted entity and falls back or collapses inspector", () => {
  const ctx = makeCtx({
    inspectorEntity: "talent",
    inspectorCollapsed: false,
    inspectorMaximized: true,
    openTalentIds: ["c-1", "c-2"],
    selectedCandidateId: "c-1",
    candidateDetailsCache: { "c-1": makeCandidateDetails("c-1", "Ada") },
    openJobIds: ["j-1"],
    inspectedJobId: "j-1",
    jobBoardsCache: { "j-1": { stages: [], cards: [] } as never },
    jobNotesCache: { "j-1": [] },
    jobAttachmentsCache: { "j-1": [] },
    openClientIds: ["cl-1"],
    inspectedClientId: "cl-1",
    clientJobsCache: { "cl-1": [] },
    clientNotesCache: { "cl-1": [] },
    openEventIds: ["ev-1"],
    inspectedEventId: "ev-1",
    eventCache: { "ev-1": makeEvent("ev-1") },
    eventNotesCache: { "ev-1": [] },
  });

  closeAllTabs(ctx, "talent");
  assert.deepEqual(ctx.openTalentIds, []);
  assert.equal(ctx.selectedCandidateId, null);
  assert.deepEqual(ctx.candidateDetailsCache, {});
  assert.equal(ctx.inspectorEntity, "job");
  assert.equal(ctx.inspectorCollapsed, false);

  closeAllTabs(ctx, "job");
  assert.deepEqual(ctx.openJobIds, []);
  assert.equal(ctx.inspectedJobId, null);
  assert.deepEqual(ctx.jobBoardsCache, {});
  assert.deepEqual(ctx.jobNotesCache, {});
  assert.deepEqual(ctx.jobAttachmentsCache, {});
  assert.equal(ctx.inspectorEntity, "client");

  closeAllTabs(ctx, "client");
  assert.deepEqual(ctx.openClientIds, []);
  assert.equal(ctx.inspectedClientId, null);
  assert.deepEqual(ctx.clientJobsCache, {});
  assert.deepEqual(ctx.clientNotesCache, {});
  assert.equal(ctx.inspectorEntity, "event");

  closeAllTabs(ctx, "event");
  assert.deepEqual(ctx.openEventIds, []);
  assert.equal(ctx.inspectedEventId, null);
  assert.deepEqual(ctx.eventCache, {});
  assert.deepEqual(ctx.eventNotesCache, {});
  assert.equal(ctx.inspectorCollapsed, true);
  assert.equal(ctx.inspectorMaximized, false);
});
