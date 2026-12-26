<script lang="ts">
  import {
    AlertTriangle,
    CheckCircle2,
    Cloud,
    CloudDownload,
    CloudUpload,
    Loader2,
    Trash2,
    X,
  } from "@lucide/svelte";
  import { isTauri, type BulkFileAction, type BulkFileResult, type FileKind } from "../../lib/api";

  let {
    selectedCount,
    localOnlySelectedCount,
    serverOnlySelectedCount,
    syncBusy,
    activeAction,
    bulkResult,
    resolveFileName,
    onClearSelection,
    onRunBulk,
    onRequestBulkAction,
    onDismissResult,
  }: {
    selectedCount: number;
    localOnlySelectedCount: number;
    serverOnlySelectedCount: number;
    syncBusy: boolean;
    activeAction: BulkFileAction | null;
    bulkResult: BulkFileResult | null;
    resolveFileName: (kind: FileKind, id: string) => string;
    onClearSelection: () => void;
    onRunBulk: (action: BulkFileAction) => void;
    onRequestBulkAction: (action: "remove_local" | "remove_remote") => void;
    onDismissResult: () => void;
  } = $props();

  const desktopOnlyTooltip = isTauri
    ? undefined
    : "Available only in the LocalATS desktop app";
</script>

{#if selectedCount > 0}
  <div class="flex flex-col gap-2 rounded-lg border border-blue/40 bg-mantle px-4 py-2.5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <span class="rounded bg-blue/15 px-2 py-0.5 text-xs font-semibold text-blue">
          {selectedCount} selected
        </span>
        <button
          type="button"
          onclick={onClearSelection}
          class="inline-flex cursor-pointer items-center gap-1 text-xs text-subtext-0 hover:text-text"
        >
          <X class="size-3" />
          <span>Clear</span>
        </button>
      </div>

      <div class="flex flex-wrap items-center gap-1.5">
        <button
          type="button"
          disabled={!isTauri || syncBusy}
          title={desktopOnlyTooltip ?? "Upload selected local files to server"}
          onclick={() => onRunBulk("backup")}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-green hover:text-green disabled:cursor-not-allowed disabled:opacity-50"
        >
          {#if activeAction === "backup"}
            <Loader2 class="size-3.5 animate-spin" />
          {:else}
            <CloudUpload class="size-3.5" />
          {/if}
          <span>Back up to server</span>
        </button>

        <button
          type="button"
          disabled={!isTauri || syncBusy}
          title={desktopOnlyTooltip ?? "Download selected server files to this device"}
          onclick={() => onRunBulk("download")}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-50"
        >
          {#if activeAction === "download"}
            <Loader2 class="size-3.5 animate-spin" />
          {:else}
            <CloudDownload class="size-3.5" />
          {/if}
          <span>Download locally</span>
        </button>

        <button
          type="button"
          disabled={!isTauri || syncBusy}
          title={desktopOnlyTooltip ?? "Remove local copies that are safely stored on the server"}
          onclick={() => onRequestBulkAction("remove_local")}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-yellow hover:text-yellow disabled:cursor-not-allowed disabled:opacity-50"
        >
          {#if activeAction === "remove_local"}
            <Loader2 class="size-3.5 animate-spin" />
          {:else}
            <Trash2 class="size-3.5" />
          {/if}
          <span>Remove local copy</span>
        </button>

        <button
          type="button"
          disabled={syncBusy}
          title="Remove server copies that still exist locally (last-copy files are protected)"
          onclick={() => onRequestBulkAction("remove_remote")}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-red/40 bg-red/10 px-2.5 py-1.5 text-xs font-medium text-red transition hover:bg-red/20 disabled:cursor-not-allowed disabled:opacity-50"
        >
          {#if activeAction === "remove_remote"}
            <Loader2 class="size-3.5 animate-spin" />
          {:else}
            <Cloud class="size-3.5" />
          {/if}
          <span>Remove from server</span>
        </button>
      </div>
    </div>

    {#if localOnlySelectedCount > 0 || serverOnlySelectedCount > 0}
      <div class="flex items-center gap-1.5 text-[0.6875rem] text-yellow">
        <AlertTriangle class="size-3 shrink-0" />
        <span>
          Last-copy safety is enforced:
          {#if localOnlySelectedCount > 0}
            {localOnlySelectedCount} local-only file{localOnlySelectedCount === 1 ? "" : "s"} cannot have local copy removed.
          {/if}
          {#if serverOnlySelectedCount > 0}
            {serverOnlySelectedCount} server-only file{serverOnlySelectedCount === 1 ? "" : "s"} cannot be removed from server.
          {/if}
        </span>
      </div>
    {/if}
  </div>
{/if}

{#if bulkResult}
  {@const okCount = bulkResult.succeeded.length}
  {@const skipCount = bulkResult.skipped.length}
  {@const failCount = bulkResult.failed.length}
  <div
    class={`rounded-lg border px-4 py-2.5 text-xs ${
      failCount > 0
        ? "border-red/40 bg-red/10 text-red"
        : skipCount > 0
          ? "border-yellow/40 bg-yellow/10 text-yellow"
          : "border-green/40 bg-green/10 text-green"
    }`}
  >
    <div class="flex items-center justify-between gap-2">
      <div class="flex items-center gap-2 font-medium">
        {#if failCount > 0}
          <AlertTriangle class="size-4 shrink-0" />
        {:else}
          <CheckCircle2 class="size-4 shrink-0" />
        {/if}
        <span>
          {okCount} succeeded, {skipCount} skipped, {failCount} failed
        </span>
      </div>
      <button
        type="button"
        aria-label="Dismiss result summary"
        onclick={onDismissResult}
        class="cursor-pointer rounded p-0.5 opacity-80 hover:opacity-100"
      >
        <X class="size-3.5" />
      </button>
    </div>

    {#if bulkResult.skipped.length > 0 || bulkResult.failed.length > 0}
      <ul class="mt-2 space-y-1 text-[0.6875rem] text-subtext-1">
        {#each bulkResult.skipped as skip (`skip:${skip.kind}:${skip.id}`)}
          <li>
            Skipped <span class="font-medium text-text">{resolveFileName(skip.kind, skip.id)}</span>: {skip.reason}
          </li>
        {/each}
        {#each bulkResult.failed as fail (`fail:${fail.kind}:${fail.id}`)}
          <li class="text-red">
            Failed <span class="font-medium">{resolveFileName(fail.kind, fail.id)}</span>: {fail.error}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}
