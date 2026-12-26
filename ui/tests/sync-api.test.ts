import test from "node:test";
import assert from "node:assert/strict";
import { syncApi, type OrphanFileTarget } from "../src/lib/api/sync.ts";

test("cleanupServerOrphans sends POST with JSON Content-Type and { orphans, dry_run } body", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const captured: Array<{
    url: string;
    method: string | undefined;
    contentType: string | null;
    body: unknown;
  }> = [];

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    input: RequestInfo | URL,
    init?: RequestInit
  ) => {
    const headers = new Headers(init?.headers);
    captured.push({
      url: String(input),
      method: init?.method,
      contentType: headers.get("Content-Type"),
      body: typeof init?.body === "string" ? JSON.parse(init.body) : null,
    });
    return new Response(
      JSON.stringify({
        scope: "server",
        deleted_count: 0,
        skipped_count: 1,
        failed_count: 0,
        entries: [],
      }),
      {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }
    );
  }) as typeof fetch;

  const orphans: OrphanFileTarget[] = [
    { kind: "resume", file_name: "stale_orphan.pdf" },
  ];

  await syncApi.cleanupServerOrphans(orphans, true);
  await syncApi.cleanupServerOrphans(orphans);

  assert.equal(captured.length, 2);

  assert.equal(captured[0].url, "/api/storage/files/orphans/cleanup");
  assert.equal(captured[0].method, "POST");
  assert.equal(captured[0].contentType, "application/json");
  assert.deepEqual(captured[0].body, { orphans, dry_run: true });

  assert.equal(captured[1].url, "/api/storage/files/orphans/cleanup");
  assert.equal(captured[1].method, "POST");
  assert.equal(captured[1].contentType, "application/json");
  assert.deepEqual(captured[1].body, { orphans, dry_run: false });
});

test("bulkRemoveRemoteFiles formats thrown errors into failed entries", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    throw new Error("Server unreachable");
  }) as typeof fetch;

  const result = await syncApi.bulkRemoveRemoteFiles([
    { kind: "resume", id: "res-123" },
  ]);

  assert.deepEqual(result.succeeded, []);
  assert.deepEqual(result.skipped, []);
  assert.equal(result.failed.length, 1);
  assert.deepEqual(result.failed[0], {
    kind: "resume",
    id: "res-123",
    error: "Server unreachable",
  });
});
