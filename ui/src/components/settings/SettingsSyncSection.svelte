<script lang="ts">
  import { onMount } from "svelte";
  import {
    AlertCircle,
    CheckCircle2,
    Cloud,
    Lock,
    Plug,
    RefreshCw,
    RotateCcw,
    Save,
    Trash2,
  } from "@lucide/svelte";
  import {
    api,
    type DefaultStorageMode,
    type SaveSyncConfigRequest,
    type SyncConfig,
    type SyncConflictRecord,
    type SyncConflictResolution,
    type SyncConnectionState,
    type SyncStatusInfo,
  } from "../../lib/api";
  import { isTauri } from "../../lib/api/client";
  import { formatBytes, formatError, formatTimestamp } from "../../lib/format";
  import { syncStore } from "../../lib/state.svelte";
  import Select from "../Select.svelte";

  type IntervalOption = {
    value: number;
    label: string;
  };

  type StorageModeOption = {
    value: DefaultStorageMode;
    label: string;
  };

  const intervalOptions: IntervalOption[] = [
    { value: 30, label: "Every 30 seconds" },
    { value: 60, label: "Every 1 minute" },
    { value: 300, label: "Every 5 minutes" },
    { value: 900, label: "Every 15 minutes" },
  ];

  const storageModeOptions: StorageModeOption[] = [
    { value: "local_only", label: "Local only" },
    { value: "both", label: "Both (local + server)" },
    {
      value: "server_only",
      label: "Server only (delete local after verified upload)",
    },
  ];

  type TestResult =
    | { ok: true; info: SyncStatusInfo }
    | { ok: false; error: string };

  let loading = $state(isTauri);
  let testing = $state(false);
  let testResult = $state<TestResult | null>(null);

  let enabled = $state(false);
  let serverUrl = $state("");
  let authToken = $state("");
  let clearAuthToken = $state(false);
  let retryingConflictKey = $state<string | null>(null);
  let syncIntervalSecs = $state(60);
  let defaultStorageMode = $state<DefaultStorageMode>("both");

  function hydrateForm(config: SyncConfig) {
    enabled = config.enabled;
    serverUrl = config.server_url;
    authToken = "";
    clearAuthToken = false;
    syncIntervalSecs =
      Number.isFinite(config.sync_interval_secs) && config.sync_interval_secs > 0
        ? config.sync_interval_secs
        : 60;
    defaultStorageMode = config.default_storage_mode;
  }

  function sanitizeInterval(value: number): number {
    return Number.isFinite(value) && value > 0 ? Math.floor(value) : 60;
  }

  function conflictKey(c: SyncConflictRecord): string {
    return `${c.table}:${c.record_id}`;
  }

  onMount(async () => {
    if (!isTauri) {
      void syncStore.initSyncStore();
      if (!syncStore.storageSummary) {
        void syncStore.loadStorage();
      }
      return;
    }

    try {
      await syncStore.initSyncStore();
      if (syncStore.syncConfig) {
        hydrateForm(syncStore.syncConfig);
      }
    } finally {
      loading = false;
    }
  });

  async function handleSave() {
    if (!isTauri || syncStore.syncBusy || testing) return;
    const base = syncStore.syncConfig;
    const trimmedToken = authToken.trim();
    const config: SaveSyncConfigRequest = {
      enabled,
      server_url: serverUrl.trim(),
      auth_token: clearAuthToken ? null : trimmedToken || null,
      clear_auth_token: clearAuthToken ? true : null,
      device_id: base?.device_id ?? null,
      sync_interval_secs: sanitizeInterval(syncIntervalSecs),
      default_storage_mode: defaultStorageMode,
    };
    const saved = await syncStore.saveSyncConfig(config);
    if (saved) {
      hydrateForm(saved);
    }
  }

  async function handleTestConnection() {
    if (!isTauri || testing || clearAuthTokenPending) return;
    const url = serverUrl.trim();
    if (!url) {
      testResult = { ok: false, error: "Enter a server URL to test." };
      return;
    }
    testing = true;
    testResult = null;
    try {
      const info = await api.testServerConnection(url, authToken.trim() || null);
      if (info) {
        testResult = { ok: true, info };
      } else {
        testResult = { ok: false, error: "Connection test returned no response." };
      }
    } catch (e) {
      testResult = { ok: false, error: formatError(e) };
    } finally {
      testing = false;
    }
  }

  async function handleSyncNow() {
    if (!isTauri || syncStore.syncBusy || testing) return;
    await syncStore.triggerSyncNow();
  }

  async function handleRetryConflict(conflict: SyncConflictRecord) {
    if (!isTauri || retryingConflictKey) return;
    const key = conflictKey(conflict);
    retryingConflictKey = key;
    try {
      await syncStore.retrySyncConflict(conflict.table, conflict.record_id);
    } finally {
      retryingConflictKey = null;
    }
  }

  async function handleResolveConflict(
    conflict: SyncConflictRecord,
    resolution: SyncConflictResolution
  ) {
    if (!isTauri || retryingConflictKey) return;
    const key = conflictKey(conflict);
    retryingConflictKey = key;
    try {
      await syncStore.resolveSyncConflict(conflict.table, conflict.record_id, resolution);
    } finally {
      retryingConflictKey = null;
    }
  }

  function canMergeConflict(conflict: SyncConflictRecord): boolean {
    if (conflict.direction === "pull") return false;
    if (conflict.reason !== "unique_constraint_conflict") return false;
    return (
      conflict.table === "tags" ||
      conflict.table === "candidate_sources" ||
      conflict.table === "candidate_profiles" ||
      conflict.table === "job_applications"
    );
  }

  function stateLabel(state: SyncConnectionState): string {
    switch (state) {
      case "synced":
        return "Synced";
      case "connected_syncing":
        return "Syncing";
      case "error":
        return "Error";
      case "offline":
      default:
        return "Offline";
    }
  }

  function stateBadgeClass(state: SyncConnectionState): string {
    switch (state) {
      case "synced":
        return "bg-green/15 text-green";
      case "connected_syncing":
        return "bg-blue/15 text-blue";
      case "error":
        return "bg-red/15 text-red";
      case "offline":
      default:
        return "bg-surface-1 text-subtext-0";
    }
  }

  const knownInterval = $derived(
    intervalOptions.some((opt) => opt.value === syncIntervalSecs)
  );
  const intervalSelectOptions = $derived([
    ...intervalOptions.map((opt) => ({
      value: String(opt.value),
      label: opt.label,
    })),
    ...(knownInterval
      ? []
      : [
          {
            value: String(syncIntervalSecs),
            label: `Every ${syncIntervalSecs} seconds`,
          },
        ]),
  ]);
  const lastSyncedAt = $derived(
    syncStore.syncStatus.last_synced_at ?? syncStore.syncConfig?.last_synced_at ?? null
  );
  const hasSavedToken = $derived(Boolean(syncStore.syncConfig?.has_auth_token));
  const clearAuthTokenPending = $derived(clearAuthToken && !authToken.trim());
</script>

<section class="rounded-lg border border-surface-0 bg-mantle p-4">
  <div class="flex items-start gap-2.5">
    <Cloud class="mt-0.5 size-4 shrink-0 text-blue" />
    <div class="flex-1">
      <div class="flex items-center justify-between gap-2">
        <h2 class="text-sm font-semibold text-text">Sync &amp; Storage</h2>
        {#if isTauri}
          {#if loading}
            <span class="text-[0.6875rem] text-subtext-0">Loading...</span>
          {:else}
            <span
              class={`rounded px-1.5 py-0.5 text-[0.625rem] font-medium ${stateBadgeClass(syncStore.syncStatus.state)}`}
            >
              {stateLabel(syncStore.syncStatus.state)}
            </span>
          {/if}
        {/if}
      </div>
      <p class="mt-0.5 text-xs text-subtext-0">
        {#if isTauri}
          Sync your local database and attachments with a self-hosted <code>localats-server</code>.
        {:else}
          Browser mode connects directly to <code>localats-server</code>.
        {/if}
      </p>

      {#if isTauri}
        <div class="mt-3 flex flex-col gap-2">
          <div class="flex items-center justify-between gap-4 rounded-md border border-surface-0 bg-base px-3.5 py-3">
            <div>
              <h3 class="text-xs font-semibold text-text">Enable Sync</h3>
              <p class="mt-0.5 text-xs text-subtext-0">
                Automatically synchronize changes and files with the configured server.
              </p>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={enabled}
              aria-label="Toggle server sync"
              disabled={loading}
              onclick={() => (enabled = !enabled)}
              class={`relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full transition-colors disabled:opacity-60 ${
                enabled ? "bg-blue" : "bg-surface-1"
              }`}
            >
              <span
                class={`inline-block size-3.5 rounded-full bg-base transition-transform ${
                  enabled ? "translate-x-4.5" : "translate-x-1"
                }`}
              ></span>
            </button>
          </div>

          <div class="flex flex-col gap-3 rounded-md border border-surface-0 bg-base px-3.5 py-3">
            <label class="flex flex-col gap-1">
              <span class="text-xs font-semibold text-text">Server URL</span>
              <input
                type="url"
                bind:value={serverUrl}
                oninput={() => (testResult = null)}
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
                      disabled={loading || testing || syncStore.syncBusy}
                      onclick={() => {
                        clearAuthToken = true;
                        authToken = "";
                        testResult = null;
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
                  testResult = null;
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
                    const parsed = Number(v);
                    syncIntervalSecs = Number.isFinite(parsed) && parsed > 0 ? Math.floor(parsed) : 60;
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
                disabled={loading || testing || syncStore.syncBusy}
                onclick={() => void handleSave()}
                class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-60"
              >
                <Save class="size-3.5" />
                Save
              </button>

              <button
                type="button"
                disabled={loading || testing || syncStore.syncBusy || clearAuthTokenPending}
                onclick={() => void handleTestConnection()}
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
                disabled={loading || testing || syncStore.syncBusy}
                onclick={() => void handleSyncNow()}
                class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-3 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-60"
              >
                <RefreshCw
                  class={`size-3.5 ${
                    syncStore.syncBusy || syncStore.syncStatus.state === "connected_syncing"
                      ? "animate-spin"
                      : ""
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

          <div class="rounded-md border border-surface-0 bg-base px-3.5 py-3">
            <div class="grid gap-2 text-xs sm:grid-cols-3">
              <div>
                <div class="text-[0.6875rem] text-subtext-0">Last synced</div>
                <div class="mt-0.5 font-medium text-text">{formatTimestamp(lastSyncedAt, { emptyLabel: "Never" })}</div>
              </div>
              <div>
                <div class="text-[0.6875rem] text-subtext-0">Pending changes</div>
                <div class="mt-0.5 font-medium text-text">{syncStore.syncStatus.pending_changes}</div>
              </div>
              <div>
                <div class="text-[0.6875rem] text-subtext-0">Pending uploads</div>
                <div class="mt-0.5 font-medium text-text">{syncStore.syncStatus.pending_uploads}</div>
              </div>
            </div>

            {#if (syncStore.syncStatus.last_conflict_count ?? 0) > 0}
              {@const conflictCount = syncStore.syncStatus.last_conflict_count ?? 0}
              {@const quarantinedCount = syncStore.syncConflicts.length}
              <div class="mt-2.5 flex items-center gap-1.5 rounded-md border border-yellow/30 bg-yellow/10 px-2.5 py-1.5 text-xs text-yellow">
                <AlertCircle class="size-3.5 shrink-0" />
                <span>
                  {#if quarantinedCount > 0}
                    {conflictCount} sync {conflictCount === 1 ? "conflict" : "conflicts"} recorded on last sync ({quarantinedCount} quarantined for review below).
                  {:else}
                    {conflictCount} sync {conflictCount === 1 ? "conflict" : "conflicts"} resolved automatically (most recent change kept) on last sync.
                  {/if}
                </span>
              </div>
            {/if}

            {#if syncStore.syncStatus.last_error}
              <div class="mt-2.5 flex items-start gap-2 rounded-md border border-red/30 bg-red/10 px-2.5 py-2 text-xs text-red">
                <AlertCircle class="mt-0.5 size-3.5 shrink-0" />
                <span class="break-words">{syncStore.syncStatus.last_error}</span>
              </div>
            {/if}
          </div>

          {#if syncStore.syncConflicts.length > 0}
            <div class="rounded-md border border-yellow/30 bg-base px-3.5 py-3">
              <div class="flex items-center justify-between gap-2">
                <div class="flex items-center gap-1.5 text-xs font-semibold text-yellow">
                  <AlertCircle class="size-3.5 shrink-0" />
                  <span>
                    Quarantined Sync Conflicts ({syncStore.syncConflicts.length})
                  </span>
                </div>
              </div>
              <p class="mt-0.5 text-[0.6875rem] text-subtext-0">
                These incoming updates could not be applied automatically. Retry to queue them again.
              </p>

              <ul class="mt-2.5 divide-y divide-surface-0 rounded-md border border-surface-0 bg-mantle">
                {#each syncStore.syncConflicts as conflict (conflictKey(conflict))}
                  {@const key = conflictKey(conflict)}
                  {@const isRetrying = retryingConflictKey === key}
                  <li class="flex flex-wrap items-start justify-between gap-2 px-3 py-2 text-xs">
                    <div class="min-w-0 flex-1">
                      <div class="flex flex-wrap items-center gap-1.5">
                        <span class="rounded bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-semibold uppercase text-yellow">
                          {conflict.table}
                        </span>
                        <span class="truncate font-mono text-[0.6875rem] text-text" title={conflict.record_id}>
                          {conflict.record_id}
                        </span>
                      </div>
                      <div class="mt-1 break-words text-[0.6875rem] text-subtext-1">
                        {conflict.reason}
                      </div>
                      <div class="mt-0.5 text-[0.625rem] text-overlay-0">
                        Quarantined {formatTimestamp(conflict.quarantined_at, { emptyLabel: "Never" })} · Incoming {formatTimestamp(conflict.incoming_updated_at, { emptyLabel: "Never" })} · Existing {formatTimestamp(conflict.existing_updated_at, { emptyLabel: "Never" })}
                      </div>
                    </div>

                    <div class="flex shrink-0 flex-wrap items-center gap-1.5">
                      {#if canMergeConflict(conflict)}
                        <button
                          type="button"
                          disabled={Boolean(retryingConflictKey) || syncStore.syncBusy}
                          onclick={() =>
                            void handleResolveConflict(conflict, "merge_into_existing")}
                          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-blue/40 bg-blue/10 px-2 py-1 text-[0.6875rem] font-medium text-blue transition hover:bg-blue/20 disabled:cursor-not-allowed disabled:opacity-60"
                        >
                          <span>Merge</span>
                        </button>
                      {/if}
                      {#if conflict.direction !== "pull" && conflict.reason === "unique_constraint_conflict" && conflict.table === "candidate_profiles"}
                        <button
                          type="button"
                          disabled={Boolean(retryingConflictKey) || syncStore.syncBusy}
                          onclick={() =>
                            void handleResolveConflict(conflict, "keep_both_clear_email")}
                          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-green/40 bg-green/10 px-2 py-1 text-[0.6875rem] font-medium text-green transition hover:bg-green/20 disabled:cursor-not-allowed disabled:opacity-60"
                        >
                          <span>Keep both</span>
                        </button>
                      {/if}
                      <button
                        type="button"
                        disabled={Boolean(retryingConflictKey) || syncStore.syncBusy}
                        onclick={() => void handleResolveConflict(conflict, "discard_local")}
                        class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-red/40 bg-red/10 px-2 py-1 text-[0.6875rem] font-medium text-red transition hover:bg-red/20 disabled:cursor-not-allowed disabled:opacity-60"
                      >
                        <Trash2 class="size-3" />
                        <span>Discard</span>
                      </button>
                      <button
                        type="button"
                        disabled={Boolean(retryingConflictKey) || syncStore.syncBusy}
                        onclick={() => void handleRetryConflict(conflict)}
                        class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-yellow/40 bg-yellow/10 px-2.5 py-1 text-[0.6875rem] font-medium text-yellow transition hover:bg-yellow/20 disabled:cursor-not-allowed disabled:opacity-60"
                      >
                        <RotateCcw class={`size-3 ${isRetrying ? "animate-spin" : ""}`} />
                        <span>Retry</span>
                      </button>
                    </div>
                  </li>
                {/each}
              </ul>
            </div>
          {/if}
        </div>
      {:else}
        <div class="mt-3 flex flex-col gap-2">
          <div class="rounded-md border border-surface-0 bg-base px-3.5 py-3 text-xs text-subtext-0">
            This browser session connects directly to <code class="text-text">localats-server</code>, so no server URL configuration is needed here.
          </div>

          {#if syncStore.storageSummary}
            {@const summary = syncStore.storageSummary}
            <div class="grid grid-cols-2 gap-2 rounded-md border border-surface-0 bg-base px-3.5 py-3 text-xs sm:grid-cols-4">
              <div>
                <div class="text-[0.6875rem] text-subtext-0">Total files</div>
                <div class="mt-0.5 font-medium text-text">{summary.total_count}</div>
              </div>
              <div>
                <div class="text-[0.6875rem] text-subtext-0">Server only</div>
                <div class="mt-0.5 font-medium text-text">{summary.server_only_count}</div>
              </div>
              <div>
                <div class="text-[0.6875rem] text-subtext-0">Both</div>
                <div class="mt-0.5 font-medium text-text">{summary.both_count}</div>
              </div>
              <div>
                <div class="text-[0.6875rem] text-subtext-0">Server size</div>
                <div class="mt-0.5 font-medium text-text">{formatBytes(summary.server_bytes)}</div>
              </div>
            </div>
          {/if}
        </div>
      {/if}
    </div>
  </div>
</section>
