<script lang="ts">
  import { onMount } from "svelte";
  import {
    AlertCircle,
    CheckCircle2,
    Cloud,
    Plug,
    RefreshCw,
    Save,
  } from "@lucide/svelte";
  import {
    api,
    type DefaultStorageMode,
    type SyncConfig,
    type SyncConnectionState,
    type SyncStatusInfo,
  } from "../../lib/api";
  import { isTauri } from "../../lib/api/client";
  import { formatError } from "../../lib/format";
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
  let syncIntervalSecs = $state(60);
  let defaultStorageMode = $state<DefaultStorageMode>("both");

  function hydrateForm(config: SyncConfig) {
    enabled = config.enabled;
    serverUrl = config.server_url;
    authToken = config.auth_token ?? "";
    syncIntervalSecs = config.sync_interval_secs;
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
    if (!isTauri || syncStore.syncBusy) return;
    const base = syncStore.syncConfig;
    const config: SyncConfig = {
      enabled,
      server_url: serverUrl.trim(),
      auth_token: authToken.trim() || null,
      device_id: base?.device_id ?? "",
      sync_interval_secs: syncIntervalSecs,
      default_storage_mode: defaultStorageMode,
      last_sync_seq: base?.last_sync_seq ?? 0,
      last_synced_at: base?.last_synced_at ?? null,
    };
    const saved = await syncStore.saveSyncConfig(config);
    if (saved) {
      hydrateForm(saved);
    }
  }

  async function handleTestConnection() {
    if (!isTauri || testing) return;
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
    if (!isTauri || syncStore.syncBusy) return;
    await syncStore.triggerSyncNow();
  }

  function formatBytes(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
    if (bytes < 1024) return `${bytes} B`;
    const units = ["KB", "MB", "GB", "TB"];
    let value = bytes / 1024;
    let unitIdx = 0;
    while (value >= 1024 && unitIdx < units.length - 1) {
      value /= 1024;
      unitIdx += 1;
    }
    return `${value >= 10 ? value.toFixed(1).replace(/\.0$/, "") : value.toFixed(2).replace(/\.?0+$/, "")} ${units[unitIdx]}`;
  }

  function formatTimestamp(iso: string | null): string {
    if (!iso) return "Never";
    try {
      const date = new Date(iso);
      if (Number.isNaN(date.getTime())) return iso;
      return date.toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch {
      return iso;
    }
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

            <label class="flex flex-col gap-1">
              <span class="text-xs font-semibold text-text">Access Token</span>
              <input
                type="password"
                bind:value={authToken}
                oninput={() => (testResult = null)}
                disabled={loading}
                autocomplete="off"
                placeholder="Matches LOCALATS_TOKEN"
                class="w-full rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none disabled:opacity-60"
              />
            </label>

            <div class="grid gap-3 sm:grid-cols-2">
              <div class="flex flex-col gap-1">
                <span class="text-xs font-semibold text-text">Sync Interval</span>
                <Select
                  ariaLabel="Sync Interval"
                  disabled={loading}
                  value={String(syncIntervalSecs)}
                  options={intervalSelectOptions}
                  onchange={(v) => (syncIntervalSecs = Number(v))}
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
                disabled={loading || syncStore.syncBusy}
                onclick={() => void handleSave()}
                class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-60"
              >
                <Save class="size-3.5" />
                Save
              </button>

              <button
                type="button"
                disabled={loading || testing || syncStore.syncBusy}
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
                disabled={loading || syncStore.syncBusy}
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
                <div class="mt-0.5 font-medium text-text">{formatTimestamp(lastSyncedAt)}</div>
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
              <div class="mt-2.5 flex items-center gap-1.5 rounded-md border border-yellow/30 bg-yellow/10 px-2.5 py-1.5 text-xs text-yellow">
                <AlertCircle class="size-3.5 shrink-0" />
                <span>
                  {conflictCount} sync {conflictCount === 1 ? "conflict" : "conflicts"} resolved automatically (most recent change kept) on last sync.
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
