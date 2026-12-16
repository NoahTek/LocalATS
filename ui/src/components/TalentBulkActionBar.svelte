<script lang="ts">
  import { Archive, Download, Pencil, Send, Trash2 } from "@lucide/svelte";

  interface Props {
    selectedCount: number;
    visibleCount: number;
    allVisibleSelected: boolean;
    showingArchived: boolean;
    bulkBusy: boolean;
    confirmBulkDelete: boolean;
    onSelectAll: () => void;
    onClear: () => void;
    onSubmitSelected: () => void;
    onOpenBulkEdit: () => void;
    onExportCsv: () => void;
    onToggleArchiveSelected: () => void;
    onRequestDelete: () => void;
    onCancelDelete: () => void;
    onConfirmDelete: () => void;
  }

  let {
    selectedCount,
    visibleCount,
    allVisibleSelected,
    showingArchived,
    bulkBusy,
    confirmBulkDelete,
    onSelectAll,
    onClear,
    onSubmitSelected,
    onOpenBulkEdit,
    onExportCsv,
    onToggleArchiveSelected,
    onRequestDelete,
    onCancelDelete,
    onConfirmDelete,
  }: Props = $props();
</script>

<div class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-blue/50 bg-blue/10 px-4 py-2">
  <div class="flex items-center gap-3 text-xs">
    <span class="font-semibold text-blue">
      {selectedCount} candidate{selectedCount === 1 ? "" : "s"} selected
    </span>
    {#if !allVisibleSelected && visibleCount > 0}
      <button
        type="button"
        onclick={onSelectAll}
        class="cursor-pointer font-medium text-text underline hover:text-blue"
      >
        Select all {visibleCount}
      </button>
    {/if}
    <button
      type="button"
      onclick={onClear}
      class="cursor-pointer text-subtext-0 hover:text-text"
    >
      Clear
    </button>
  </div>

  <div class="flex items-center gap-2">
    <button
      type="button"
      disabled={bulkBusy}
      onclick={onSubmitSelected}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-2.5 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
    >
      <Send class="size-3" />
      <span>Submit to Job</span>
    </button>

    <button
      type="button"
      disabled={bulkBusy}
      onclick={onOpenBulkEdit}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-semibold text-text transition hover:bg-surface-1 disabled:opacity-50"
    >
      <Pencil class="size-3" />
      <span>Edit Selected</span>
    </button>

    <button
      type="button"
      disabled={bulkBusy}
      onclick={onExportCsv}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-semibold text-text transition hover:bg-surface-1 disabled:opacity-50"
    >
      <Download class="size-3" />
      <span>Export CSV</span>
    </button>

    <button
      type="button"
      disabled={bulkBusy}
      onclick={onToggleArchiveSelected}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-yellow/40 bg-yellow/10 px-2.5 py-1 text-xs font-semibold text-yellow transition hover:bg-yellow/20 disabled:opacity-50"
    >
      <Archive class="size-3" />
      <span>{showingArchived ? "Unarchive Selected" : "Archive Selected"}</span>
    </button>

    {#if confirmBulkDelete}
      <button
        type="button"
        disabled={bulkBusy}
        onclick={onConfirmDelete}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-red px-2.5 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
      >
        <Trash2 class="size-3" />
        <span>{bulkBusy ? "Deleting..." : `Confirm Delete (${selectedCount})`}</span>
      </button>
      <button
        type="button"
        disabled={bulkBusy}
        onclick={onCancelDelete}
        class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs text-subtext-0 hover:text-text disabled:opacity-50"
      >
        Cancel
      </button>
    {:else}
      <button
        type="button"
        disabled={bulkBusy}
        onclick={onRequestDelete}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-red/40 bg-red/10 px-2.5 py-1 text-xs font-semibold text-red transition hover:bg-red/20 disabled:opacity-50"
      >
        <Trash2 class="size-3" />
        <span>Delete Selected</span>
      </button>
    {/if}
  </div>
</div>
