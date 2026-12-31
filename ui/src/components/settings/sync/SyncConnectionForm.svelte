<script lang="ts">
  import {
    AlertCircle,
    CheckCircle2,
    Lock,
    Plug,
    RefreshCw,
    Save,
    Trash2,
  } from "@lucide/svelte";
  import type { DefaultStorageMode, SyncConnectionState } from "../../../lib/api";
  import Select from "../../Select.svelte";
  import {
    buildIntervalSelectOptions,
    sanitizeInterval,
    storageModeOptions,
    type TestResult,
  } from "./syncHelpers";

  let {
    serverUrl = $bindable(),
    authToken = $bindable(),
    clearAuthToken = $bindable(),
    syncIntervalSecs = $bindable(),
    defaultStorageMode = $bindable(),
    loading,
    testing,
    syncBusy,
    syncState,
    hasSavedToken,
    clearAuthTokenPending,
    testResult,
    onclearTestResult,
    onsave,
    ontest,
    onsyncNow,
  }: {
    serverUrl: string;
    authToken: string;
    clearAuthToken: boolean;
    syncIntervalSecs: number;
    defaultStorageMode: DefaultStorageMode;
    loading: boolean;
    testing: boolean;
    syncBusy: boolean;
    syncState: SyncConnectionState;
    hasSavedToken: boolean;
    clearAuthTokenPending: boolean;
    testResult: TestResult | null;
    onclearTestResult: () => void;
    onsave: () => void | Promise<void>;
    ontest: () => void | Promise<void>;
    onsyncNow: () => void | Promise<void>;
  } = $props();

  const intervalSelectOptions = $derived(
    buildIntervalSelectOptions(syncIntervalSecs)
  );
</script>

<div class="flex flex-col gap-3 rounded-md border border-surface-0 bg-base px-3.5 py-3">
  <label class="flex flex-col gap-1">
    <span class="text-xs font-semibold text-text">Server URL</span>
    <input
      type="url"
      bind:value={serverUrl}
      oninput={onclearTestResult}
      disabled={loading}
      placeholder="https://ats.example.com or http://100.x.y.z:3000"
      class="w-full rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none disabled:opacity-60"
    />
  </label>

  <div class="flex flex-col gap-1">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <span class="text-xs font-semibold text-text">Access Token</span>
      {#if hasSavedToken && !clearAuthToken}
        <div class="flex items-center gap-2">
          <span class="inline-flex items-center gap-1 rounded bg-green/15 px-1.5 py-0.5 text-[0.625rem] font-medium text-green">
            <Lock class="size-2.5" />
            Saved (stored securely)
          </span>
          <button
            type="button"
            disabled={loading || testing || syncBusy}
            onclick={() => {
              clearAuthToken = true;
              authToken = "";
              onclearTestResult();
            }}
            class="inline-flex cursor-pointer items-center gap-1 rounded border border-red/30 bg-red/10 px-1.5 py-0.5 text-[0.625rem] font-medium text-red transition hover:bg-red/20 disabled:cursor-not-allowed disabled:opacity-60"
          >
            <Trash2 class="size-2.5" />
            Clear token
          </button>
        </div>
      {:else if clearAuthToken}
        <div class="flex items-center gap-2">
          <span class="text-[0.625rem] font-medium text-yellow">
            Will be cleared on Save
          </span>
          <button
            type="button"
            onclick={() => (clearAuthToken = false)}
            class="cursor-pointer text-[0.625rem] font-medium text-blue hover:underline"
          >
            Undo
          </button>
        </div>
      {/if}
    </div>
    <input
      type="password"
      aria-label="Access Token"
      bind:value={authToken}
      oninput={() => {
        onclearTestResult();
        if (authToken.trim()) clearAuthToken = false;
      }}
      disabled={loading}
      autocomplete="off"
      placeholder={hasSavedToken && !clearAuthToken
        ? "Enter a new token to replace the saved one"
        : "Matches LOCALATS_TOKEN"}
      class="w-full rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none disabled:opacity-60"
    />
  </div>

  <div class="grid gap-3 sm:grid-cols-2">
    <div class="flex flex-col gap-1">
      <span class="text-xs font-semibold text-text">Sync Interval</span>
      <Select
        ariaLabel="Sync Interval"
        disabled={loading}
        value={String(syncIntervalSecs)}
        options={intervalSelectOptions}
        onchange={(v) => {
          syncIntervalSecs = sanitizeInterval(Number(v));
        }}
      />
    </div>

    <div class="flex flex-col gap-1">
      <span class="text-xs font-semibold text-text">Default File Storage Mode</span>
      <Select
        ariaLabel="Default File Storage Mode"
        disabled={loading}
        bind:value={defaultStorageMode}
        options={storageModeOptions}
      />
    </div>
  </div>

  <div class="flex flex-wrap items-center gap-2 pt-1">
    <button
      type="button"
      disabled={loading || testing || syncBusy}
      onclick={() => void onsave()}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-60"
    >
      <Save class="size-3.5" />
      Save
    </button>

    <button
      type="button"
      disabled={loading || testing || syncBusy || clearAuthTokenPending}
      onclick={() => void ontest()}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-3 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-60"
    >
      {#if testing}
        <RefreshCw class="size-3.5 animate-spin" />
      {:else}
        <Plug class="size-3.5" />
      {/if}
      Test connection
    </button>

    <button
      type="button"
      disabled={loading || testing || syncBusy}
      onclick={() => void onsyncNow()}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-3 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-60"
    >
      <RefreshCw
        class={`size-3.5 ${
          syncBusy || syncState === "connected_syncing" ? "animate-spin" : ""
        }`}
      />
      Sync now
    </button>
  </div>

  {#if clearAuthTokenPending}
    <p class="text-[0.6875rem] text-yellow">
      Save to clear token first, or enter a new token to test.
    </p>
  {/if}

  {#if testResult}
    {#if testResult.ok}
      <div class="flex items-start gap-2 rounded-md border border-green/30 bg-green/10 px-2.5 py-2 text-xs text-green">
        <CheckCircle2 class="mt-0.5 size-3.5 shrink-0" />
        <span>
          Connected (server revision <strong>{testResult.info.server_seq}</strong>, pending local changes: <strong>{testResult.info.pending_local_changes}</strong>).
        </span>
      </div>
    {:else}
      <div class="flex items-start gap-2 rounded-md border border-red/30 bg-red/10 px-2.5 py-2 text-xs text-red">
        <AlertCircle class="mt-0.5 size-3.5 shrink-0" />
        <span class="break-words">{testResult.error}</span>
      </div>
    {/if}
  {/if}
</div>
