<script lang="ts">
  import { ExternalLink, Info, RefreshCw } from "@lucide/svelte";
  import { api, isTauri, type UpdateCheckResult } from "../../lib/api";

  const APP_VERSION = typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.2.1";
  let checkingUpdates = $state(false);
  let updateResult = $state<UpdateCheckResult | null>(null);
  let updateError = $state<string | null>(null);

  async function handleCheckUpdates() {
    checkingUpdates = true;
    updateError = null;
    try {
      updateResult = await api.checkForUpdates(APP_VERSION);
    } catch (e) {
      updateError = e instanceof Error ? e.message : String(e);
    } finally {
      checkingUpdates = false;
    }
  }
</script>

<section class="rounded-lg border border-surface-0 bg-mantle p-4">
  <div class="flex items-start gap-2.5">
    <Info class="mt-0.5 size-4 shrink-0 text-blue" />
    <div class="flex-1">
      <div class="flex items-center justify-between gap-2">
        <h2 class="text-sm font-semibold text-text">About LocalATS</h2>
        <div class="flex items-center gap-2">
          <span class="rounded bg-surface-0 px-2 py-0.5 text-[0.6875rem] font-semibold text-blue">
            v{APP_VERSION}
          </span>
          <button
            type="button"
            disabled={checkingUpdates}
            onclick={() => void handleCheckUpdates()}
            class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1 text-[0.6875rem] font-medium text-text transition hover:bg-surface-0 disabled:opacity-50"
          >
            <RefreshCw class={`size-3 ${checkingUpdates ? "animate-spin" : ""}`} />
            <span>{checkingUpdates ? "Checking..." : "Check for Updates"}</span>
          </button>
        </div>
      </div>
      <p class="mt-0.5 text-xs text-subtext-0">
        Local-first applicant tracking system for recruiting agencies.
      </p>

      {#if updateError}
        <div class="mt-3 rounded-md border border-red/40 bg-red/10 px-3 py-2 text-xs text-red">
          Could not check for updates: {updateError}
        </div>
      {:else if updateResult?.status === "update_available"}
        <div class="mt-3 flex items-center justify-between gap-3 rounded-md border border-green/40 bg-green/10 px-3 py-2 text-xs text-green">
          <span>
            Update available: <strong>v{updateResult.latestVersion}</strong>
          </span>
          <a
            href={updateResult.releaseUrl}
            target="_blank"
            rel="noopener noreferrer"
            class="inline-flex items-center gap-1 font-semibold underline hover:brightness-110"
          >
            <span>Download Release</span>
            <ExternalLink class="size-3" />
          </a>
        </div>
      {:else if updateResult?.status === "up_to_date"}
        <div class="mt-3 rounded-md border border-surface-1 bg-base px-3 py-2 text-xs text-subtext-0">
          You're up to date (v{updateResult.currentVersion}).
        </div>
      {:else if updateResult?.status === "no_releases"}
        <div class="mt-3 flex items-center justify-between gap-3 rounded-md border border-surface-1 bg-base px-3 py-2 text-xs text-subtext-0">
          <span>No published GitHub releases found yet.</span>
          <a
            href={updateResult.releaseUrl}
            target="_blank"
            rel="noopener noreferrer"
            class="inline-flex items-center gap-1 font-medium text-blue hover:underline"
          >
            <span>Releases</span>
            <ExternalLink class="size-3" />
          </a>
        </div>
      {/if}

      <dl class="mt-3 grid grid-cols-1 gap-2 rounded-md border border-surface-0 bg-base px-3.5 py-3 text-xs sm:grid-cols-2">
        <div>
          <dt class="text-[0.6875rem] text-overlay-0">Runtime</dt>
          <dd class="mt-0.5 font-medium text-text">
            {isTauri ? "Tauri Desktop" : "Web Server"}
          </dd>
        </div>
        <div>
          <dt class="text-[0.6875rem] text-overlay-0">Storage &amp; Search</dt>
          <dd class="mt-0.5 font-medium text-text">SQLite + FTS5 (Local)</dd>
        </div>
      </dl>
    </div>
  </div>
</section>
