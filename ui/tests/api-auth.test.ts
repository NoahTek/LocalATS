import test from "node:test";
import assert from "node:assert/strict";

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

test("api.ts sends stored Bearer token from sessionStorage and falls back to window.prompt on 401", async () => {
  const { api } = await import("../src/lib/api.ts");
  const { registerAuthTokenPrompt } = await import("../src/lib/api/client.ts");
  registerAuthTokenPrompt(null);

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

test("apiFetchBlob sends stored Bearer token from sessionStorage and retries once on 401 prompt", async () => {
  const { apiFetchBlob, registerAuthTokenPrompt } = await import("../src/lib/api/client.ts");
  registerAuthTokenPrompt(null);

  const calls: Array<{ url: string; auth: string | null }> = [];
  let attempt = 0;

  (globalThis as unknown as { window: { prompt: () => string } }).window = {
    prompt: () => "blob-token-456",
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
    return new Response("hello-blob", {
      status: 200,
      headers: { "Content-Type": "text/plain" },
    });
  }) as typeof fetch;

  store.clear();
  store.set("localats.authToken", "stale-token");
  const blob = await apiFetchBlob("/api/resumes/1/file");
  assert.equal(await blob.text(), "hello-blob");
  assert.equal(calls.length, 2);
  assert.equal(calls[0].url, "/api/resumes/1/file");
  assert.equal(calls[0].auth, "Bearer stale-token");
  assert.equal(calls[1].auth, "Bearer blob-token-456");
  assert.equal(store.get("localats.authToken"), "blob-token-456");
});

test("registered auth prompt handler is used instead of window.prompt and stores trimmed token in sessionStorage", async () => {
  const { apiFetch, registerAuthTokenPrompt } = await import("../src/lib/api/client.ts");

  let windowPromptCalled = false;
  let handlerCalls = 0;
  let attempt = 0;
  const calls: Array<{ auth: string | null }> = [];

  (globalThis as unknown as { window: { prompt: () => string } }).window = {
    prompt: () => {
      windowPromptCalled = true;
      return "should-not-be-used";
    },
  };

  registerAuthTokenPrompt(async () => {
    handlerCalls++;
    return "  modal-token-789  ";
  });

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    _input: RequestInfo | URL,
    init?: RequestInit
  ) => {
    attempt++;
    const headers = new Headers(init?.headers);
    calls.push({ auth: headers.get("Authorization") });

    if (attempt === 1) {
      return new Response(JSON.stringify({ error: "Unauthorized" }), { status: 401 });
    }
    return new Response(JSON.stringify({ ok: true }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  }) as typeof fetch;

  try {
    store.clear();
    const res = await apiFetch<{ ok: boolean }>("/api/clients");
    assert.deepEqual(res, { ok: true });
    assert.equal(windowPromptCalled, false);
    assert.equal(handlerCalls, 1);
    assert.equal(calls.length, 2);
    assert.equal(calls[0].auth, null);
    assert.equal(calls[1].auth, "Bearer modal-token-789");
    assert.equal(store.get("localats.authToken"), "modal-token-789");
  } finally {
    registerAuthTokenPrompt(null);
  }
});

test("cancelled custom auth prompt handler does not retry and clears sessionStorage token", async () => {
  const { apiFetch, registerAuthTokenPrompt } = await import("../src/lib/api/client.ts");

  let handlerCalls = 0;
  let fetchCalls = 0;

  (globalThis as unknown as { window: { prompt: () => string } }).window = {
    prompt: () => {
      throw new Error("window.prompt should not be called");
    },
  };

  registerAuthTokenPrompt(async () => {
    handlerCalls++;
    return null;
  });

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    fetchCalls++;
    return new Response(JSON.stringify({ error: "Unauthorized" }), { status: 401 });
  }) as typeof fetch;

  try {
    store.clear();
    store.set("localats.authToken", "expired-token");
    await assert.rejects(() => apiFetch("/api/clients"), /Unauthorized/);
    assert.equal(handlerCalls, 1);
    assert.equal(fetchCalls, 1);
    assert.equal(store.has("localats.authToken"), false);
  } finally {
    registerAuthTokenPrompt(null);
  }
});

test("retry returning 401 clears stored token from sessionStorage and throws without re-prompting", async () => {
  const { apiFetch, registerAuthTokenPrompt } = await import("../src/lib/api/client.ts");

  let handlerCalls = 0;
  const calls: Array<{ auth: string | null }> = [];

  registerAuthTokenPrompt(async () => {
    handlerCalls++;
    return "wrong-retry-token";
  });

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async (
    _input: RequestInfo | URL,
    init?: RequestInit
  ) => {
    const headers = new Headers(init?.headers);
    calls.push({ auth: headers.get("Authorization") });
    return new Response(JSON.stringify({ error: "Unauthorized" }), { status: 401 });
  }) as typeof fetch;

  try {
    store.clear();
    store.set("localats.authToken", "stale-token");
    await assert.rejects(() => apiFetch("/api/clients"), /Unauthorized/);
    assert.equal(handlerCalls, 1);
    assert.equal(calls.length, 2);
    assert.equal(calls[0].auth, "Bearer stale-token");
    assert.equal(calls[1].auth, "Bearer wrong-retry-token");
    assert.equal(store.has("localats.authToken"), false);
  } finally {
    registerAuthTokenPrompt(null);
  }
});

test("retry returning 401 preserves a newer token written concurrently to sessionStorage", async () => {
  const { apiFetch, registerAuthTokenPrompt } = await import("../src/lib/api/client.ts");

  let attempt = 0;

  registerAuthTokenPrompt(async () => "retry-token-old");

  (globalThis as unknown as { fetch: typeof fetch }).fetch = (async () => {
    attempt++;
    if (attempt === 2) {
      // Simulate another request rotating sessionStorage while the retry is in flight
      store.set("localats.authToken", "newer-token");
    }
    return new Response(JSON.stringify({ error: "Unauthorized" }), { status: 401 });
  }) as typeof fetch;

  try {
    store.clear();
    store.set("localats.authToken", "initial-token");
    await assert.rejects(() => apiFetch("/api/clients"), /Unauthorized/);
    assert.equal(attempt, 2);
    assert.equal(store.get("localats.authToken"), "newer-token");
  } finally {
    registerAuthTokenPrompt(null);
  }
});
