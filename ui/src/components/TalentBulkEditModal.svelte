<script lang="ts">
  import { X } from "@lucide/svelte";
  import { ats } from "../lib/state.svelte";
  import Select from "./Select.svelte";

  interface Props {
    selectedIds: number[];
    bulkBusy: boolean;
    onSetBusy: (busy: boolean) => void;
    onClose: () => void;
    onApplied: () => void;
  }

  let { selectedIds, bulkBusy, onSetBusy, onClose, onApplied }: Props = $props();

  let applySource = $state(false);
  let editSource = $state("bulk_sourcing");
  let applyTitle = $state(false);
  let editTitle = $state("");
  let applyCompany = $state(false);
  let editCompany = $state("");
  let applyTags = $state(false);
  let editTags = $state("");
  let editTagMode = $state<"append" | "replace">("append");

  async function submitBulkEdit(e: SubmitEvent) {
    e.preventDefault();
    if (!applySource && !applyTitle && !applyCompany && !applyTags) {
      onClose();
      return;
    }
    onSetBusy(true);
    try {
      await ats.bulkUpdateCandidates(selectedIds, {
        source: applySource ? editSource : undefined,
        current_title: applyTitle ? (editTitle.trim() || null) : undefined,
        current_company: applyCompany ? (editCompany.trim() || null) : undefined,
        tags: applyTags ? (editTags.trim() || null) : undefined,
        tagMode: editTagMode,
      });
      onApplied();
    } finally {
      onSetBusy(false);
    }
  }
</script>

<div class="fixed inset-0 z-50 flex items-center justify-center bg-crust/75 p-4 backdrop-blur-xs">
  <div class="w-full max-w-md rounded-xl border border-surface-1 bg-mantle shadow-2xl">
    <div class="flex items-center justify-between border-b border-surface-0 px-4 py-3">
      <h2 class="text-sm font-bold text-text">
        Bulk Edit {selectedIds.length} Candidate{selectedIds.length === 1 ? "" : "s"}
      </h2>
      <button
        type="button"
        onclick={onClose}
        class="cursor-pointer rounded p-1 text-overlay-0 hover:bg-surface-0 hover:text-text"
        aria-label="Close bulk edit modal"
      >
        <X class="size-4" />
      </button>
    </div>

    <form onsubmit={submitBulkEdit} class="space-y-3 p-4 text-xs">
      <p class="text-[0.6875rem] text-subtext-0">
        Check only the fields you want to update across all selected candidates.
      </p>

      <!-- Source -->
      <div class="rounded-md border border-surface-0 bg-base p-2.5">
        <label class="flex cursor-pointer items-center gap-2 font-semibold text-text">
          <input type="checkbox" bind:checked={applySource} class="accent-blue" />
          <span>Update Source</span>
        </label>
        {#if applySource}
          <div class="mt-2">
            <Select
              ariaLabel="Bulk update source"
              bind:value={editSource}
              options={[
                { value: "naukri", label: "Naukri" },
                { value: "direct", label: "Direct" },
                { value: "bulk_sourcing", label: "Bulk Sourcing" },
                { value: "resume_ingestion", label: "CV Ingest" },
                { value: "linkedin", label: "LinkedIn" },
                { value: "referral", label: "Referral" },
              ]}
            />
          </div>
        {/if}
      </div>

      <!-- Current Title -->
      <div class="rounded-md border border-surface-0 bg-base p-2.5">
        <label class="flex cursor-pointer items-center gap-2 font-semibold text-text">
          <input type="checkbox" bind:checked={applyTitle} class="accent-blue" />
          <span>Update Current Title</span>
        </label>
        {#if applyTitle}
          <input
            type="text"
            bind:value={editTitle}
            placeholder="e.g. Equity Dealer (leave empty to clear)"
            class="mt-2 w-full rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text focus:border-blue focus:outline-none"
          />
        {/if}
      </div>

      <!-- Current Company -->
      <div class="rounded-md border border-surface-0 bg-base p-2.5">
        <label class="flex cursor-pointer items-center gap-2 font-semibold text-text">
          <input type="checkbox" bind:checked={applyCompany} class="accent-blue" />
          <span>Update Current Company</span>
        </label>
        {#if applyCompany}
          <input
            type="text"
            bind:value={editCompany}
            placeholder="e.g. Sharekhan (leave empty to clear)"
            class="mt-2 w-full rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text focus:border-blue focus:outline-none"
          />
        {/if}
      </div>

      <!-- Tags -->
      <div class="rounded-md border border-surface-0 bg-base p-2.5">
        <label class="flex cursor-pointer items-center gap-2 font-semibold text-text">
          <input type="checkbox" bind:checked={applyTags} class="accent-blue" />
          <span>Update Skills & Tags</span>
        </label>
        {#if applyTags}
          <div class="mt-2 space-y-2">
            <div class="flex items-center gap-3 text-[0.6875rem] text-subtext-0">
              <label class="flex cursor-pointer items-center gap-1">
                <input type="radio" bind:group={editTagMode} value="append" class="accent-blue" />
                Append to existing
              </label>
              <label class="flex cursor-pointer items-center gap-1">
                <input type="radio" bind:group={editTagMode} value="replace" class="accent-blue" />
                Replace existing
              </label>
            </div>
            <input
              type="text"
              bind:value={editTags}
              placeholder="Comma-separated, e.g. Equity, NISM, Derivatives"
              class="w-full rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text focus:border-blue focus:outline-none"
            />
          </div>
        {/if}
      </div>

      <div class="flex justify-end gap-2 pt-2">
        <button
          type="button"
          disabled={bulkBusy}
          onclick={onClose}
          class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs text-subtext-0 hover:text-text"
        >
          Cancel
        </button>
        <button
          type="submit"
          disabled={bulkBusy}
          class="cursor-pointer rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
        >
          {bulkBusy ? "Applying..." : `Apply to ${selectedIds.length}`}
        </button>
      </div>
    </form>
  </div>
</div>
