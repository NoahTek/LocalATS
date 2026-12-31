export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function tauriInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

const AUTH_TOKEN_STORAGE_KEY = "localats.authToken";

export type AuthTokenPromptHandler = () => Promise<string | null>;

let authTokenPromptHandler: AuthTokenPromptHandler | null = null;

export function registerAuthTokenPrompt(handler: AuthTokenPromptHandler | null): void {
  authTokenPromptHandler = handler;
}

function getStoredAuthToken(): string | null {
  if (typeof sessionStorage === "undefined") return null;
  const val = sessionStorage.getItem(AUTH_TOKEN_STORAGE_KEY)?.trim();
  return val ? val : null;
}

function setStoredAuthToken(token: string | null) {
  if (typeof sessionStorage === "undefined") return;
  if (token && token.trim()) {
    sessionStorage.setItem(AUTH_TOKEN_STORAGE_KEY, token.trim());
  } else {
    sessionStorage.removeItem(AUTH_TOKEN_STORAGE_KEY);
  }
}

let authPromptPromise: Promise<string | null> | null = null;

function promptForAuthToken(): Promise<string | null> {
  if (authPromptPromise) return authPromptPromise;
  authPromptPromise = Promise.resolve()
    .then(async () => {
      if (authTokenPromptHandler) {
        return await authTokenPromptHandler();
      }
      if (typeof window !== "undefined" && typeof window.prompt === "function") {
        return window.prompt("LocalATS requires an access token (LOCALATS_TOKEN):");
      }
      return null;
    })
    .then((entered) => {
      const trimmed = entered?.trim();
      if (trimmed) {
        setStoredAuthToken(trimmed);
        return trimmed;
      }
      setStoredAuthToken(null);
      return null;
    })
    .finally(() => {
      authPromptPromise = null;
    });
  return authPromptPromise;
}

export const DEFAULT_FETCH_TIMEOUT_MS = 30_000;

export async function fetchWithTimeout(
  input: RequestInfo | URL,
  init?: RequestInit,
  timeoutMs = DEFAULT_FETCH_TIMEOUT_MS
): Promise<Response> {
  const controller = new AbortController();
  const callerSignal = init?.signal;

  const onCallerAbort = () => {
    controller.abort(callerSignal?.reason);
  };

  if (callerSignal) {
    if (callerSignal.aborted) {
      controller.abort(callerSignal.reason);
    } else {
      callerSignal.addEventListener("abort", onCallerAbort, { once: true });
    }
  }

  const timer = setTimeout(() => {
    controller.abort(new Error(`Request timed out after ${timeoutMs}ms`));
  }, timeoutMs);

  try {
    return await fetch(input, { ...init, signal: controller.signal });
  } finally {
    clearTimeout(timer);
    if (callerSignal) {
      callerSignal.removeEventListener("abort", onCallerAbort);
    }
  }
}

async function apiFetchRaw(
  path: string,
  init?: RequestInit,
  allowAuthPrompt = true,
  timeoutMs = DEFAULT_FETCH_TIMEOUT_MS
): Promise<Response> {
  const headers = new Headers(init?.headers);
  const token = getStoredAuthToken();
  if (token && !headers.has("Authorization")) {
    headers.set("Authorization", `Bearer ${token}`);
  }

  const res = await fetchWithTimeout(path, { ...init, headers }, timeoutMs);
  if (res.status === 401 && allowAuthPrompt && typeof window !== "undefined") {
    const currentToken = getStoredAuthToken();
    const resolvedToken =
      currentToken && currentToken !== token ? currentToken : await promptForAuthToken();
    if (resolvedToken) {
      return apiFetchRaw(path, init, false, timeoutMs);
    }
  }
  if (res.status === 401 && !allowAuthPrompt && token) {
    if (getStoredAuthToken() === token) {
      setStoredAuthToken(null);
    }
  }

  if (!res.ok) {
    const text = await res.text();
    let msg = text || `Request failed (${res.status})`;
    try {
      const parsed = JSON.parse(text) as { error?: string };
      if (parsed?.error) msg = parsed.error;
    } catch {
      // keep raw text
    }
    throw new Error(msg);
  }
  return res;
}

export async function apiFetch<T>(
  path: string,
  init?: RequestInit,
  allowAuthPrompt = true,
  timeoutMs = DEFAULT_FETCH_TIMEOUT_MS
): Promise<T> {
  const res = await apiFetchRaw(path, init, allowAuthPrompt, timeoutMs);
  if (res.status === 204) {
    return undefined as T;
  }
  const text = await res.text();
  if (!text) {
    return undefined as T;
  }
  const contentType = res.headers.get("content-type")?.toLowerCase() ?? "";
  if (contentType.includes("text/html")) {
    throw new Error(`Expected JSON response from ${path}, received HTML (${res.status})`);
  }
  try {
    return JSON.parse(text) as T;
  } catch {
    const preview = text.trim().slice(0, 120);
    throw new Error(
      `Expected JSON response from ${path}, received invalid JSON (${contentType || "unknown content-type"}): ${preview}`
    );
  }
}

export async function apiFetchBlob(
  path: string,
  init?: RequestInit,
  timeoutMs = DEFAULT_FETCH_TIMEOUT_MS
): Promise<Blob> {
  const res = await apiFetchRaw(path, init, true, timeoutMs);
  return res.blob();
}

export function apiJson<T>(
  path: string,
  method: string,
  body?: unknown,
  timeoutMs = DEFAULT_FETCH_TIMEOUT_MS
): Promise<T> {
  return apiFetch<T>(
    path,
    {
      method,
      headers: { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    },
    true,
    timeoutMs
  );
}

export function toResumeFormData(files: File[]): FormData {
  const form = new FormData();
  for (const file of files) {
    form.append("files", file, file.name);
  }
  return form;
}
