<script lang="ts">
  import { AlertCircle, RotateCcw, Trash2 } from "@lucide/svelte";
  import type {
    SyncConflictRecord,
    SyncConflictResolution,
  } from "../../../lib/api";
  import { formatTimestamp } from "../../../lib/format";
  import {
    canKeepBothConflict,
    canMergeConflict,
    conflictKey,
  } from "./syncHelpers";

  let {
    conflicts,
    retryingConflictKey,
    syncBusy,
    onretry,
    onresolve,
  }: {
    conflicts: SyncConflictRecord[];
    retryingConflictKey: string | null;
    syncBusy: boolean;
    onretry: (conflict: SyncConflictRecord) => void | Promise<void>;
    onresolve: (
      conflict: SyncConflictRecord,
      resolution: SyncConflictResolution
    ) => void | Promise<void>;
  } = $props();
</script>

{#if conflicts.length > 0}
  <div class="rounded-md border border-yellow/30 bg-base px-3.5 py-3">
    <div class="flex items-center justify-between gap-2">
      <div class="flex items-center gap-1.5 text-xs font-semibold text-yellow">
        <AlertCircle class="size-3.5 shrink-0" />
        <span>
          Quarantined Sync Conflicts ({conflicts.length})
        </span>
      </div>
    </div>
    <p class="mt-0.5 text-[0.6875rem] text-subtext-0">
      These incoming updates could not be applied automatically. Retry to queue them again.
    </p>

    <ul class="mt-2.5 divide-y divide-surface-0 rounded-md border border-surface-0 bg-mantle">
      {#each conflicts as conflict (conflictKey(conflict))}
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
                disabled={Boolean(retryingConflictKey) || syncBusy}
                onclick={() => void onresolve(conflict, "merge_into_existing")}
                class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-blue/40 bg-blue/10 px-2 py-1 text-[0.6875rem] font-medium text-blue transition hover:bg-blue/20 disabled:cursor-not-allowed disabled:opacity-60"
              >
                <span>Merge</span>
              </button>
            {/if}
            {#if canKeepBothConflict(conflict)}
              <button
                type="button"
                disabled={Boolean(retryingConflictKey) || syncBusy}
                onclick={() => void onresolve(conflict, "keep_both_clear_email")}
                class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-green/40 bg-green/10 px-2 py-1 text-[0.6875rem] font-medium text-green transition hover:bg-green/20 disabled:cursor-not-allowed disabled:opacity-60"
              >
                <span>Keep both</span>
              </button>
            {/if}
            <button
              type="button"
              disabled={Boolean(retryingConflictKey) || syncBusy}
              onclick={() => void onresolve(conflict, "discard_local")}
              class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-red/40 bg-red/10 px-2 py-1 text-[0.6875rem] font-medium text-red transition hover:bg-red/20 disabled:cursor-not-allowed disabled:opacity-60"
            >
              <Trash2 class="size-3" />
              <span>Discard</span>
            </button>
            <button
              type="button"
              disabled={Boolean(retryingConflictKey) || syncBusy}
              onclick={() => void onretry(conflict)}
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
