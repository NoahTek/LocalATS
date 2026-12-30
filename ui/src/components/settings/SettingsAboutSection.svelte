<script lang="ts">
  import { onMount } from "svelte";
  import { Download, ExternalLink, Info, RefreshCw, RotateCw } from "@lucide/svelte";
  import {
    api,
    isTauri,
    type UpdateCheckResult,
    type UpdateProgress,
  } from "../../lib/api";
  import { formatBytes, isSafeHttpUrl } from "../../lib/format";
  import { renderMarkdownHtml } from "../../lib/utils/markdown";

  const RELEASES_FALLBACK_URL = "https://github.com/NoahTek/LocalATS/releases";
  const FALLBACK_VERSION = typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.2.5";
  let displayVersion = $state(FALLBACK_VERSION);
  let checkingUpdates = $state(false);
  let installingUpdate = $state(false);
  let installCompleted = $state(false);
  let updateProgress = $state<UpdateProgress | null>(null);
  let updateResult = $state<UpdateCheckResult | null>(null);
  let updateError = $state<string | null>(null);

  onMount(() => {
    void api.getAppVersion(FALLBACK_VERSION).then((v) => {
      displayVersion = v;
    });
  });

  const progressPercent = $derived.by(() => {
    if (!updateProgress?.totalBytes || updateProgress.totalBytes <= 0) return null;
    return Math.min(100, Math.round((updateProgress.downloadedBytes / updateProgress.totalBytes) * 100));
  });

  const safeReleaseUrl = $derived(
    isSafeHttpUrl(updateResult?.releaseUrl) ? updateResult!.releaseUrl : RELEASES_FALLBACK_URL
  );

  const releaseNotesHtml = $derived(
    updateResult?.notes?.trim() ? renderMarkdownHtml(updateResult.notes.trim()) : ""
  );

  async function handleCheckUpdates() {
    checkingUpdates = true;
    updateError = null;
    installCompleted = false;
    updateProgress = null;
    try {
      updateResult = await api.checkForUpdates(displayVersion);
    } catch (e) {
      updateError = e instanceof Error ? e.message : String(e);
    } finally {
      checkingUpdates = false;
    }
  }

  async function handleInstallUpdate() {
    installingUpdate = true;
    updateError = null;
    installCompleted = false;
    updateProgress = { phase: "downloading", downloadedBytes: 0, totalBytes: null };
    try {
      await api.installUpdate((progress) => {
        updateProgress = progress;
      });
      installCompleted = true;
    } catch (e) {
      updateError = e instanceof Error ? e.message : String(e);
    } finally {
      installingUpdate = false;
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
            v{displayVersion}
          </span>
          <button
            type="button"
            disabled={checkingUpdates || installingUpdate}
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
        <div class="mt-3 flex items-center justify-between gap-3 rounded-md border border-red/40 bg-red/10 px-3 py-2 text-xs text-red">
          <span>Update failed: {updateError}</span>
          <a
            href={safeReleaseUrl}
            target="_blank"
            rel="noopener noreferrer"
            class="inline-flex shrink-0 items-center gap-1 font-medium underline hover:brightness-110"
          >
            <span>Releases</span>
            <ExternalLink class="size-3" />
          </a>
        </div>
      {:else if updateResult?.status === "update_available"}
        <div class="mt-3 rounded-md border border-green/40 bg-green/10 px-3 py-2.5 text-xs text-green">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <span>
              Update available: <strong>v{updateResult.latestVersion}</strong>
            </span>

            <div class="flex items-center gap-2.5">
              {#if updateResult.canAutoInstall}
                {#if installCompleted}
                  <button
                    type="button"
                    onclick={() => void api.relaunchApp()}
                    class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-green px-2.5 py-1 text-[0.6875rem] font-semibold text-base transition hover:brightness-110"
                  >
                    <RotateCw class="size-3" />
                    <span>Restart Now</span>
                  </button>
                {:else}
                  <button
                    type="button"
                    disabled={installingUpdate}
                    onclick={() => void handleInstallUpdate()}
                    class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-green px-2.5 py-1 text-[0.6875rem] font-semibold text-base transition hover:brightness-110 disabled:opacity-60"
                  >
                    <Download class={`size-3 ${installingUpdate ? "animate-bounce" : ""}`} />
                    <span>
                      {#if installingUpdate}
                        {updateProgress?.phase === "installing" ? "Installing..." : "Downloading..."}
                      {:else}
                        Install &amp; Restart
                      {/if}
                    </span>
                  </button>
                {/if}
                <a
                  href={safeReleaseUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  class="inline-flex items-center gap-1 text-[0.6875rem] font-medium underline opacity-85 hover:opacity-100"
                >
                  <span>GitHub</span>
                  <ExternalLink class="size-3" />
                </a>
              {:else}
                <a
                  href={safeReleaseUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  class="inline-flex items-center gap-1 font-semibold underline hover:brightness-110"
                >
                  <span>Download Release</span>
                  <ExternalLink class="size-3" />
                </a>
              {/if}
            </div>
          </div>

          {#if installingUpdate && updateProgress}
            <div class="mt-2.5 space-y-1">
              <div class="h-1.5 w-full overflow-hidden rounded-full bg-surface-0">
                <div
                  class={`h-full rounded-full bg-green transition-all duration-150 ${
                    progressPercent === null ? "animate-pulse" : ""
                  }`}
                  style:width={progressPercent !== null ? `${progressPercent}%` : "100%"}
                ></div>
              </div>
              <div class="flex items-center justify-between text-[0.6875rem] opacity-90">
                <span>
                  {updateProgress.phase === "installing"
                    ? "Installing update and restarting..."
                    : "Downloading update..."}
                </span>
                {#if updateProgress.phase === "downloading"}
                  <span>
                    {#if progressPercent !== null && updateProgress.totalBytes}
                      {progressPercent}% ({formatBytes(updateProgress.downloadedBytes)} / {formatBytes(updateProgress.totalBytes)})
                    {:else if updateProgress.downloadedBytes > 0}
                      {formatBytes(updateProgress.downloadedBytes)}
                    {/if}
                  </span>
                {/if}
              </div>
            </div>
          {/if}

          {#if releaseNotesHtml}
            <details class="mt-2 text-[0.6875rem] text-text/90">
              <summary class="cursor-pointer font-medium text-green hover:underline">
                Release notes
              </summary>
              <div class="cv-markdown mt-1.5 rounded border border-green/20 bg-base/60 p-2.5 text-[0.6875rem] leading-relaxed text-subtext-0 select-text">
                {@html releaseNotesHtml}
              </div>
            </details>
          {/if}
        </div>
      {:else if updateResult?.status === "up_to_date"}
        <div class="mt-3 rounded-md border border-surface-1 bg-base px-3 py-2 text-xs text-subtext-0">
          You're up to date (v{updateResult.currentVersion}).
        </div>
      {:else if updateResult?.status === "no_releases"}
        <div class="mt-3 flex items-center justify-between gap-3 rounded-md border border-surface-1 bg-base px-3 py-2 text-xs text-subtext-0">
          <span>No published GitHub releases found yet.</span>
          <a
            href={safeReleaseUrl}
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
