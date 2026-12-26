<script lang="ts">
  import { AlertTriangle, Cloud, Trash2, Wrench, X } from "@lucide/svelte";
  import { isTauri } from "../../lib/api";
  import Modal from "../Modal.svelte";

  let {
    showRepairModal,
    deleteOrphans = $bindable(),
    localRepairableCount,
    serverRepairableCount,
    orphanedCount,
    pendingBulkAction,
    selectedCount,
    localOnlySelectedCount,
    serverOnlySelectedCount,
    onCloseRepairModal,
    onConfirmRepair,
    onCloseBulkConfirmModal,
    onConfirmBulkAction,
  }: {
    showRepairModal: boolean;
    deleteOrphans: boolean;
    localRepairableCount: number;
    serverRepairableCount: number;
    orphanedCount: number;
    pendingBulkAction: "remove_local" | "remove_remote" | null;
    selectedCount: number;
    localOnlySelectedCount: number;
    serverOnlySelectedCount: number;
    onCloseRepairModal: () => void;
    onConfirmRepair: () => void;
    onCloseBulkConfirmModal: () => void;
    onConfirmBulkAction: () => void;
  } = $props();
</script>

{#if showRepairModal}
  <Modal onClose={onCloseRepairModal} ariaLabel={isTauri ? "Confirm Auto-Repair" : "Confirm Orphan Cleanup"} class="max-w-md">
    <div class="flex items-center justify-between border-b border-surface-0 px-5 py-3.5">
      <div class="flex items-center gap-2">
        <Wrench class="size-4 text-yellow" />
        <h2 class="text-sm font-semibold text-text">
          {isTauri ? "Auto-Repair Storage" : "Clean Up Server Orphans"}
        </h2>
      </div>
      <button
        type="button"
        aria-label="Close repair dialog"
        onclick={onCloseRepairModal}
        class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-text"
      >
        <X class="size-4" />
      </button>
    </div>

    <div class="space-y-3 px-5 py-4 text-xs text-subtext-1">
      {#if isTauri}
        <p>LocalATS will attempt to repair disk mismatches across both locations:</p>
        <ul class="space-y-1.5 rounded-md border border-surface-0 bg-base px-3 py-2.5">
          <li class="flex items-center justify-between gap-2">
            <span>Restore local missing/mismatched files from server</span>
            <span class="font-semibold text-text">{localRepairableCount}</span>
          </li>
          <li class="flex items-center justify-between gap-2">
            <span>Upload server missing/mismatched files from local</span>
            <span class="font-semibold text-text">{serverRepairableCount}</span>
          </li>
        </ul>
        <p class="text-[0.6875rem] text-overlay-0">
          Files missing or corrupted on both sides cannot be recovered and will be marked unrepairable.
        </p>
      {:else}
        <p class="rounded-md border border-yellow/30 bg-yellow/10 px-3 py-2 text-yellow">
          Cross-side blob repair is only available in the desktop app. Only server orphan cleanup is available here.
        </p>
      {/if}

      {#if orphanedCount > 0}
        <label class="flex cursor-pointer items-center gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-text hover:border-surface-1">
          <input
            type="checkbox"
            bind:checked={deleteOrphans}
            class="h-3.5 w-3.5 cursor-pointer accent-yellow"
          />
          <span>Delete orphaned files ({orphanedCount})</span>
        </label>
      {/if}
    </div>

    <div class="flex items-center justify-end gap-2 border-t border-surface-0 px-5 py-3">
      <button
        type="button"
        onclick={onCloseRepairModal}
        class="cursor-pointer rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-0"
      >
        Cancel
      </button>
      <button
        type="button"
        disabled={!isTauri && !deleteOrphans}
        onclick={onConfirmRepair}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-yellow/40 bg-yellow/15 px-3 py-1.5 text-xs font-medium text-yellow transition hover:bg-yellow/25 disabled:cursor-not-allowed disabled:opacity-50"
      >
        <Wrench class="size-3.5" />
        <span>{isTauri ? "Start Repair" : "Clean Up Orphans"}</span>
      </button>
    </div>
  </Modal>
{/if}

{#if pendingBulkAction}
  {@const isRemote = pendingBulkAction === "remove_remote"}
  {@const protectedCount = isRemote ? serverOnlySelectedCount : localOnlySelectedCount}
  {@const allProtected = protectedCount === selectedCount}
  <Modal
    onClose={onCloseBulkConfirmModal}
    ariaLabel={isRemote ? "Confirm Remove from Server" : "Confirm Remove Local Copies"}
    class="max-w-md"
  >
    <div class="flex items-center justify-between border-b border-surface-0 px-5 py-3.5">
      <div class="flex items-center gap-2">
        {#if isRemote}
          <Cloud class="size-4 text-red" />
        {:else}
          <Trash2 class="size-4 text-yellow" />
        {/if}
        <h2 class="text-sm font-semibold text-text">
          {isRemote ? "Remove from server?" : "Remove local copies?"}
        </h2>
      </div>
      <button
        type="button"
        aria-label="Close confirmation dialog"
        onclick={onCloseBulkConfirmModal}
        class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-text"
      >
        <X class="size-4" />
      </button>
    </div>

    <div class="space-y-3 px-5 py-4 text-xs text-subtext-1">
      <p>
        You are about to remove the {isRemote ? "server" : "local"} copy of
        <strong class="text-text">{selectedCount}</strong>
        selected {selectedCount === 1 ? "file" : "files"}.
      </p>
      {#if protectedCount > 0}
        <div class="flex items-start gap-2 rounded-md border border-yellow/30 bg-yellow/10 px-3 py-2 text-yellow">
          <AlertTriangle class="mt-0.5 size-3.5 shrink-0" />
          <span>
            {#if allProtected}
              All selected {isRemote ? "server-only" : "local-only"} {protectedCount === 1 ? "file is" : "files are"} protected as the last remaining copy, so nothing can be removed.
            {:else}
              {protectedCount} {isRemote ? "server-only" : "local-only"} {protectedCount === 1 ? "file" : "files"} will be skipped automatically to protect your last copy.
            {/if}
          </span>
        </div>
      {/if}
    </div>

    <div class="flex items-center justify-end gap-2 border-t border-surface-0 px-5 py-3">
      <button
        type="button"
        onclick={onCloseBulkConfirmModal}
        class="cursor-pointer rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-0"
      >
        Cancel
      </button>
      <button
        type="button"
        disabled={allProtected}
        onclick={onConfirmBulkAction}
        class={`inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-3 py-1.5 text-xs font-medium transition disabled:cursor-not-allowed disabled:opacity-50 ${
          isRemote
            ? "border-red/40 bg-red/15 text-red hover:bg-red/25"
            : "border-yellow/40 bg-yellow/15 text-yellow hover:bg-yellow/25"
        }`}
      >
        {#if isRemote}
          <Cloud class="size-3.5" />
          <span>Remove from server</span>
        {:else}
          <Trash2 class="size-3.5" />
          <span>Remove local copies</span>
        {/if}
      </button>
    </div>
  </Modal>
{/if}
