<script lang="ts">
  import { onMount } from "svelte";
  import { AlertCircle, Cloud } from "@lucide/svelte";
  import {
    api,
    type DefaultStorageMode,
    type SaveSyncConfigRequest,
    type SyncConfig,
    type SyncConflictRecord,
    type SyncConflictResolution,
  } from "../../lib/api";
  import { isTauri } from "../../lib/api/client";
  import { formatBytes, formatError, formatTimestamp } from "../../lib/format";
  import { syncStore } from "../../lib/state.svelte";
  import SyncConflictList from "./sync/SyncConflictList.svelte";
  import SyncConnectionForm from "./sync/SyncConnectionForm.svelte";
  import {
    conflictKey,
    sanitizeInterval,
    type TestResult,
  } from "./sync/syncHelpers";
  import SyncStatusHeader from "./sync/SyncStatusHeader.svelte";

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
    syncIntervalSecs = sanitizeInterval(config.sync_interval_secs);
    defaultStorageMode = config.default_storage_mode;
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
      <SyncStatusHeader
        {isTauri}
        {loading}
        syncState={syncStore.syncStatus.state}
      />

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

          <SyncConnectionForm
            bind:serverUrl
            bind:authToken
            bind:clearAuthToken
            bind:syncIntervalSecs
            bind:defaultStorageMode
            {loading}
            {testing}
            syncBusy={syncStore.syncBusy}
            syncState={syncStore.syncStatus.state}
            {hasSavedToken}
            {clearAuthTokenPending}
            {testResult}
            onclearTestResult={() => (testResult = null)}
            onsave={handleSave}
            ontest={handleTestConnection}
            onsyncNow={handleSyncNow}
          />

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

          <SyncConflictList
            conflicts={syncStore.syncConflicts}
            {retryingConflictKey}
            syncBusy={syncStore.syncBusy}
            onretry={handleRetryConflict}
            onresolve={handleResolveConflict}
          />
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
