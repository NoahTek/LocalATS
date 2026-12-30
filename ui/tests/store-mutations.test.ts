import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { registerHooks } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import type { AtsStoreContext } from "../src/lib/store/context.ts";
import type { SyncStoreContext } from "../src/lib/store/sync.ts";

// Node's native ESM resolver does not resolve extensionless or directory imports
// used by `ui/src/lib/store/*.ts` (e.g. `import { api } from "../api"`).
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

const { bulkSetCandidateStatus, bulkUpdateCandidates } = await import("../src/lib/store/bulk.ts");
const { deleteEventNote, loadEventNotes } = await import("../src/lib/store/calendar.ts");
const { addClientNote, selectClient } = await import("../src/lib/store/clients.ts");
const { commitReviewedIngest, handleResumeFileObjects } = await import("../src/lib/store/ingest.ts");
const {
  addJobNote,
  deleteJobNote,
  jumpToBoard,
  refreshBoard,
  selectJob,
  updateJobNote,
} = await import("../src/lib/store/jobs.ts");
const { refreshTalentPool, setSourceFilter, setTagFilter, setTalentStatusFilter } = await import(
  "../src/lib/store/talent.ts"
);
const { runStorageRepair } = await import("../src/lib/store/sync.ts");

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function makeAtsCtx(overrides: Partial<AtsStoreContext> = {}): AtsStoreContext {
  const notices: Array<{ kind: string; message: string }> = [];
  const ctx: Partial<AtsStoreContext> = {
    talentPool: [],
    candidateDetailsCache: {},
    async refreshCachedCandidate() {},
    openEventIds: [],
    eventNotesCache: {},
    openClientIds: [],
    clientNotesCache: {},
    openJobIds: [],
    jobBoardsCache: {},
    selectedJobId: null,
    stages: [],
    boardCards: [],
    ingesting: false,
    ingestingMessage: null,
    skipReviewOnMultiIngest: false,
    pendingReview: null,
    reviewModal: null,
    showNotice(kind, message) {
      notices.push({ kind, message });
    },
    async runAction(_prefix, fn) {
      return await fn();
    },
    async refreshBoard() {},
    async refreshTalentPool() {},
    async refreshTags() {},
    ...overrides,
  };
  (ctx as unknown as { __notices: typeof notices }).__notices = notices;
  return ctx as AtsStoreContext;
}

function getNotices(ctx: AtsStoreContext): Array<{ kind: string; message: string }> {
  return (ctx as unknown as { __notices: Array<{ kind: string; message: string }> }).__notices;
}

function makeSyncCtx(overrides: Partial<SyncStoreContext> = {}): SyncStoreContext & {
  notices: Array<{ kind: string; message: string }>;
} {
  const notices: Array<{ kind: string; message: string }> = [];
  return {
    syncConfig: null,
    syncStatus: { state: "idle", last_sync_at: null, last_error: null } as SyncStoreContext["syncStatus"],
    syncConflicts: [],
    storageItems: [],
    storageSummary: null,
    loadingStorage: false,
    syncBusy: false,
    lastBulkResult: null,
    localAudit: null,
    serverAudit: null,
    auditingStorage: false,
    repairingStorage: false,
    lastRepairReport: null,
    notices,
    showNotice(kind, message) {
      notices.push({ kind, message });
    },
    ...overrides,
  };
}

test("calendar deleteEventNote skips cache recreation when event tab is closed", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () =>
    jsonResponse({ ok: true })) as typeof fetch;

  const ctx = makeAtsCtx({ openEventIds: [], eventNotesCache: {} });
  await deleteEventNote(ctx, "evt-1", "note-1");

  assert.equal("evt-1" in ctx.eventNotesCache, false);
});

test("calendar loadEventNotes caches notes for event", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const sampleNotes = [
    {
      id: "note-1",
      event_id: "evt-1",
      content: "Prep questions",
      pinned: false,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    },
  ];
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () =>
    jsonResponse(sampleNotes)) as typeof fetch;

  const ctx = makeAtsCtx({ openEventIds: ["evt-1"], eventNotesCache: {} });
  await loadEventNotes(ctx, "evt-1");

  assert.deepEqual(ctx.eventNotesCache["evt-1"], sampleNotes);
});

test("calendar loadEventNotes does not repopulate cache if event tab closes in-flight", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  let resolveNotes!: () => void;
  const sampleNotes = [
    {
      id: "note-1",
      event_id: "evt-1",
      content: "Prep questions",
      pinned: false,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    },
  ];
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    await new Promise<void>((resolve) => {
      resolveNotes = resolve;
    });
    return jsonResponse(sampleNotes);
  }) as typeof fetch;

  const ctx = makeAtsCtx({ openEventIds: ["evt-1"], eventNotesCache: {} });
  const pending = loadEventNotes(ctx, "evt-1");

  // Close the event tab before the fetch resolves
  ctx.openEventIds = [];
  resolveNotes();
  await pending;

  assert.equal("evt-1" in ctx.eventNotesCache, false);
});

test("bulk updates fetch candidates missing from talentPool and report missing IDs", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const remoteProfile = {
    id: "cand-201",
    first_name: "Ada",
    last_name: "Lovelace",
    email: "ada@example.com",
    phone: null,
    linkedin_url: null,
    current_company: "Babbage Labs",
    current_title: "Mathematician",
    location: null,
    highest_education: null,
    educations_json: null,
    total_experience_years: null,
    experiences_json: null,
    additional_links_json: null,
    certifications_json: null,
    languages_json: null,
    source: "direct",
    tags: "rust",
    notes: null,
    status: "active",
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
  };

  const putBodies: Array<{ url: string; body: Record<string, unknown> }> = [];
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    input: RequestInfo | URL,
    init?: RequestInit
  ) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    if (method === "GET" && url.endsWith("/api/candidates/cand-201")) {
      return jsonResponse({ profile: remoteProfile, resumes: [], applications: [], notes: [] });
    }
    if (method === "GET" && url.endsWith("/api/candidates/cand-missing")) {
      return jsonResponse(null);
    }
    if (method === "PUT" && url.endsWith("/api/candidates/cand-201")) {
      putBodies.push({ url, body: JSON.parse(String(init?.body ?? "{}")) });
      return jsonResponse({ ...remoteProfile, ...JSON.parse(String(init?.body ?? "{}")) });
    }
    throw new Error(`Unexpected fetch: ${method} ${url}`);
  }) as typeof fetch;

  const ctx = makeAtsCtx({ talentPool: [] });
  await bulkUpdateCandidates(ctx, ["cand-201"], {
    tags: "svelte",
    tagMode: "append",
    source: "referral",
  });

  assert.equal(putBodies.length, 1);
  assert.equal(putBodies[0].body.tags, "rust, svelte");
  assert.equal(putBodies[0].body.source, "referral");
  assert.equal(getNotices(ctx).at(-1)?.kind, "success");

  await bulkSetCandidateStatus(ctx, ["cand-201"], "archived");
  assert.equal(putBodies.length, 2);
  assert.equal(putBodies[1].body.status, "archived");
  assert.equal(getNotices(ctx).at(-1)?.kind, "success");

  await assert.rejects(
    () => bulkUpdateCandidates(ctx, ["cand-missing"], { source: "referral" }),
    /Candidate not found \(cand-missing\)/
  );
  assert.equal(getNotices(ctx).at(-1)?.kind, "error");
});

test("clients addClientNote does not refresh notes cache when client tab is closed", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const calls: string[] = [];
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (input: RequestInfo | URL) => {
    calls.push(String(input));
    return jsonResponse({ id: "cn-1" });
  }) as typeof fetch;

  const ctx = makeAtsCtx({ openClientIds: [], clientNotesCache: {} });
  await addClientNote(ctx, "client-1", "Follow up next week");

  assert.equal(calls.length, 1);
  assert.equal("client-1" in ctx.clientNotesCache, false);
});

test("jobs refreshBoard only caches board in jobBoardsCache when job tab is open", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const board = { stages: [{ id: "st-1", name: "Applied", position: 0 }], cards: [] };
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () =>
    jsonResponse(board)) as typeof fetch;

  const closedCtx = makeAtsCtx({ selectedJobId: "job-1", openJobIds: [], jobBoardsCache: {} });
  await refreshBoard(closedCtx);
  assert.equal("job-1" in closedCtx.jobBoardsCache, false);
  assert.equal(closedCtx.stages.length, 1);

  const openCtx = makeAtsCtx({ selectedJobId: "job-1", openJobIds: ["job-1"], jobBoardsCache: {} });
  await refreshBoard(openCtx);
  assert.deepEqual(openCtx.jobBoardsCache["job-1"], board);
});

test("jobs note mutations skip refresh when job tab is closed", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const calls: string[] = [];
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    input: RequestInfo | URL,
    init?: RequestInit
  ) => {
    calls.push(`${init?.method ?? "GET"} ${String(input)}`);
    return jsonResponse({ id: "jn-1" });
  }) as typeof fetch;

  const ctx = makeAtsCtx({ openJobIds: [], jobNotesCache: {} });
  await addJobNote(ctx, "job-1", "Intake call notes");
  await updateJobNote(ctx, "job-1", "jn-1", "Updated notes", true);
  await deleteJobNote(ctx, "job-1", "jn-1");

  assert.equal(calls.length, 3);
  assert.equal(calls.some((c) => c.startsWith("GET ")), false);
  assert.equal("job-1" in ctx.jobNotesCache, false);
});

test("jobs note mutations ignore stale out-of-order refresh and closed tabs", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const staleNote = {
    id: "jn-1",
    job_id: "job-1",
    content: "stale",
    pinned: false,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
  };
  const freshNote = { ...staleNote, id: "jn-2", content: "fresh" };

  let resolveFirstList!: () => void;
  let listCount = 0;
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    input: RequestInfo | URL,
    init?: RequestInit
  ) => {
    const method = init?.method ?? "GET";
    const url = String(input);
    if (method === "GET" && url.includes("/notes")) {
      listCount += 1;
      if (listCount === 1) {
        await new Promise<void>((resolve) => {
          resolveFirstList = resolve;
        });
        return jsonResponse([staleNote]);
      }
      return jsonResponse([freshNote]);
    }
    return jsonResponse({ id: "jn-2" });
  }) as typeof fetch;

  const ctx = makeAtsCtx({ openJobIds: ["job-1"], jobNotesCache: {} });
  const first = addJobNote(ctx, "job-1", "stale");
  await Promise.resolve();
  await Promise.resolve();
  await updateJobNote(ctx, "job-1", "jn-2", "fresh");
  resolveFirstList();
  await first;

  assert.deepEqual(ctx.jobNotesCache["job-1"], [freshNote]);
});

test("ingest withIngestProgress keeps ingesting=true until overlapping calls settle", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const resolvers: Array<() => void> = [];
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    await new Promise<void>((resolve) => resolvers.push(resolve));
    return jsonResponse({ items: [], errors: [] });
  }) as typeof fetch;

  const ctx = makeAtsCtx();
  const f1 = new File(["a"], "one.pdf", { type: "application/pdf" });
  const f2 = new File(["b"], "two.pdf", { type: "application/pdf" });

  const p1 = handleResumeFileObjects(ctx, [f1]);
  const p2 = handleResumeFileObjects(ctx, [f2]);
  assert.equal(ctx.ingesting, true);

  // Wait one microtask so both fetches are registered
  await Promise.resolve();
  assert.equal(resolvers.length, 2);

  // Resolving only the first call must keep ingesting=true
  resolvers[0]();
  await p1;
  assert.equal(ctx.ingesting, true);

  // Resolving the second call clears ingesting
  resolvers[1]();
  await p2;
  assert.equal(ctx.ingesting, false);
  assert.equal(ctx.ingestingMessage, null);
});

test("ingest commitReviewedIngest preserves reviewModal on total failure and clears on success", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const review = { items: [], errors: [] };
  const failCtx = makeAtsCtx({ reviewModal: review, pendingReview: review });
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () =>
    jsonResponse({
      created: 0,
      updated: 0,
      skipped: 0,
      submitted: 0,
      ingested: [],
      errors: ["disk full"],
    })) as typeof fetch;

  await commitReviewedIngest(failCtx, [], "direct", null);
  assert.equal(failCtx.reviewModal, review);
  assert.equal(failCtx.pendingReview, review);
  assert.equal(getNotices(failCtx).at(-1)?.kind, "error");

  const okCtx = makeAtsCtx({ reviewModal: review, pendingReview: review });
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () =>
    jsonResponse({
      created: 1,
      updated: 0,
      skipped: 0,
      submitted: 0,
      ingested: ["cand-1"],
      errors: [],
    })) as typeof fetch;

  await commitReviewedIngest(okCtx, [], "direct", null);
  assert.equal(okCtx.reviewModal, null);
  assert.equal(okCtx.pendingReview, null);
  assert.equal(getNotices(okCtx).at(-1)?.kind, "success");
});

test("sync runStorageRepair web-mode messages when deleteOrphans=true with 0 orphans", async () => {
  const noAuditCtx = makeSyncCtx({ serverAudit: null });
  const r1 = await runStorageRepair(noAuditCtx, { deleteOrphans: true });
  assert.deepEqual(r1, { repaired: [], skipped: [], unrepairable: [], failed: [] });
  assert.equal(noAuditCtx.notices.at(-1)?.kind, "info");
  assert.match(
    noAuditCtx.notices.at(-1)?.message ?? "",
    /Run a storage audit first/
  );

  const emptyAuditCtx = makeSyncCtx({
    serverAudit: {
      scope: "server",
      total_checked: 0,
      missing_files: [],
      mismatched_hashes: [],
      orphaned_files: [],
    } as unknown as SyncStoreContext["serverAudit"],
  });
  const r2 = await runStorageRepair(emptyAuditCtx, { deleteOrphans: true });
  assert.deepEqual(r2, { repaired: [], skipped: [], unrepairable: [], failed: [] });
  assert.equal(emptyAuditCtx.notices.at(-1)?.kind, "info");
  assert.match(
    emptyAuditCtx.notices.at(-1)?.message ?? "",
    /No orphaned server files found/
  );

  const crossSideCtx = makeSyncCtx();
  const r3 = await runStorageRepair(crossSideCtx, { deleteOrphans: false });
  assert.deepEqual(r3, { repaired: [], skipped: [], unrepairable: [], failed: [] });
  assert.equal(crossSideCtx.notices.at(-1)?.kind, "info");
  assert.match(
    crossSideCtx.notices.at(-1)?.message ?? "",
    /only available in the desktop app/
  );
});

test("selectClient, selectJob, and jumpToBoard surface errors as notices", async () => {
  const clientCtx = makeAtsCtx({
    async refreshJobs() {
      throw new Error("network down");
    },
  });
  await selectClient(clientCtx, "client-1");
  assert.equal(clientCtx.selectedClientId, "client-1");
  assert.equal(getNotices(clientCtx).at(-1)?.kind, "error");
  assert.match(getNotices(clientCtx).at(-1)?.message ?? "", /Failed to load jobs for client/);

  const jobCtx = makeAtsCtx({
    async refreshBoard() {
      throw new Error("board error");
    },
  });
  await selectJob(jobCtx, "job-1");
  assert.equal(jobCtx.selectedJobId, "job-1");
  assert.equal(getNotices(jobCtx).at(-1)?.kind, "error");
  assert.match(getNotices(jobCtx).at(-1)?.message ?? "", /Failed to load job board/);

  const jumpCtx = makeAtsCtx({
    currentTab: "overview",
    async refreshJobs() {
      throw new Error("jobs error");
    },
  });
  await jumpToBoard(jumpCtx, "client-1", "job-1");
  assert.equal(jumpCtx.currentTab, "overview");
  assert.equal(getNotices(jumpCtx).at(-1)?.kind, "error");
  assert.match(getNotices(jumpCtx).at(-1)?.message ?? "", /Failed to open pipeline board/);
});

test("talent filter setters surface errors and pass tagFilter server-side", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const errCtx = makeAtsCtx({
    async refreshTalentPool() {
      throw new Error("pool unavailable");
    },
  });

  await setTalentStatusFilter(errCtx, "archived");
  assert.equal(errCtx.talentStatusFilter, "archived");
  assert.equal(getNotices(errCtx).at(-1)?.kind, "error");
  assert.match(getNotices(errCtx).at(-1)?.message ?? "", /Failed to filter candidates by status/);

  await setSourceFilter(errCtx, "referral");
  assert.equal(errCtx.sourceFilter, "referral");
  assert.equal(getNotices(errCtx).at(-1)?.kind, "error");
  assert.match(getNotices(errCtx).at(-1)?.message ?? "", /Failed to filter candidates by source/);

  await setTagFilter(errCtx, "rust");
  assert.equal(errCtx.tagFilter, "rust");
  assert.equal(getNotices(errCtx).at(-1)?.kind, "error");
  assert.match(getNotices(errCtx).at(-1)?.message ?? "", /Failed to filter candidates by tag/);

  const urls: string[] = [];
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    input: RequestInfo | URL
  ) => {
    urls.push(String(input));
    return jsonResponse([]);
  }) as typeof fetch;

  const queryCtx = makeAtsCtx({
    searchQuery: "dev",
    sourceFilter: "direct",
    talentStatusFilter: "active",
    tagFilter: "svelte",
  });
  await refreshTalentPool(queryCtx);
  assert.equal(urls.length, 1);
  const parsed = new URL(urls[0], "http://localhost");
  assert.equal(parsed.searchParams.get("tag"), "svelte");
});
