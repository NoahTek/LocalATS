import test from "node:test";
import assert from "node:assert/strict";

const store = new Map<string, string>();
(globalThis as unknown as { localStorage: Storage }).localStorage = {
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

test("api.ts sends stored Bearer token and retries once on 401 prompt", async () => {
  const { api } = await import("../src/lib/api.ts");

  const calls: Array<{ url: string; auth: string | null }> = [];
  let attempt = 0;

  (globalThis as unknown as { window: { prompt: () => string } }).window = {
    prompt: () => "secret-token-123",
  };

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    input: RequestInfo | URL,
    init?: RequestInit
  ) => {
    attempt++;
    const headers = new Headers(init?.headers);
    calls.push({ url: String(input), auth: headers.get("Authorization") });

    if (attempt === 1) {
      return new Response(JSON.stringify({ error: "Unauthorized" }), { status: 401 });
    }
    return new Response(JSON.stringify([]), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  }) as typeof fetch;

  store.clear();
  const clients = await api.listClients();
  assert.deepEqual(clients, []);
  assert.equal(calls.length, 2);
  assert.equal(calls[0].auth, null);
  assert.equal(calls[1].auth, "Bearer secret-token-123");
  assert.equal(store.get("localats.authToken"), "secret-token-123");
});
