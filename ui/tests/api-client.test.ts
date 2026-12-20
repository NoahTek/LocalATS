import test from "node:test";
import assert from "node:assert/strict";
import { apiFetch } from "../src/lib/api/client.ts";

const store = new Map<string, string>();
(globalThis as unknown as { sessionStorage: Storage }).sessionStorage = {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => {
    store.set(k, v);
  },
  removeItem: (k: string) => {
    store.delete(k);
  },
  clear: () => store.clear(),
  key: () => null,
  get length() {
    return store.size;
  },
};

test("apiFetch coalesces concurrent 401 prompts into a single window.prompt and reuses the token", async () => {
  store.clear();

  let promptCalls = 0;
  (globalThis as unknown as { window: { prompt: () => string | null } }).window = {
    prompt: () => {
      promptCalls++;
      return "  coalesced-token-xyz  ";
    },
  };

  const fetchCalls: Array<{ url: string; auth: string | null }> = [];
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    input: RequestInfo | URL,
    init?: RequestInit
  ) => {
    const url = String(input);
    const headers = new Headers(init?.headers);
    const auth = headers.get("Authorization");
    fetchCalls.push({ url, auth });

    // Yield a microtask so all parallel requests hit 401 before any prompt resolves
    await Promise.resolve();

    if (auth !== "Bearer coalesced-token-xyz") {
      return new Response(JSON.stringify({ error: "Unauthorized" }), { status: 401 });
    }
    return new Response(JSON.stringify({ ok: true, url }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  }) as typeof fetch;

  const results = await Promise.all([
    apiFetch<{ ok: boolean; url: string }>("/api/one"),
    apiFetch<{ ok: boolean; url: string }>("/api/two"),
    apiFetch<{ ok: boolean; url: string }>("/api/three"),
  ]);

  assert.equal(promptCalls, 1);
  assert.equal(store.get("localats.authToken"), "coalesced-token-xyz");
  assert.deepEqual(results, [
    { ok: true, url: "/api/one" },
    { ok: true, url: "/api/two" },
    { ok: true, url: "/api/three" },
  ]);

  const initialCalls = fetchCalls.slice(0, 3);
  const retryCalls = fetchCalls.slice(3);
  assert.equal(fetchCalls.length, 6);
  for (const call of initialCalls) {
    assert.equal(call.auth, null);
  }
  for (const call of retryCalls) {
    assert.equal(call.auth, "Bearer coalesced-token-xyz");
  }
});

test("apiFetch throws 401 error without retrying when prompt is cancelled", async () => {
  store.clear();
  store.set("localats.authToken", "stale-token");

  let promptCalls = 0;
  (globalThis as unknown as { window: { prompt: () => string | null } }).window = {
    prompt: () => {
      promptCalls++;
      return null;
    },
  };

  let fetchCalls = 0;
  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    fetchCalls++;
    return new Response(JSON.stringify({ error: "Unauthorized" }), { status: 401 });
  }) as typeof fetch;

  await assert.rejects(() => apiFetch("/api/protected"), /Unauthorized/);
  assert.equal(promptCalls, 1);
  assert.equal(fetchCalls, 1);
  assert.equal(store.get("localats.authToken"), undefined);
});
