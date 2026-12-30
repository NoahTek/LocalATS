<script lang="ts">
  import { FileUp, Search, UserPlus, X } from "@lucide/svelte";
  import { ats } from "../../lib/state.svelte";
  import Select from "../Select.svelte";

  interface Props {
    tagFilter: string | null;
    availableSources: { value: string; label: string }[];
    displayedCount: number;
    tagFilterTruncated?: boolean;
    talentPoolLimit?: number;
    onSearchInput: (value: string) => void;
    onClearSearch: () => void;
    onTagFilterChange: (value: string | null) => void;
    onToggleArchived: () => void;
  }

  let {
    tagFilter,
    availableSources,
    displayedCount,
    tagFilterTruncated = false,
    talentPoolLimit = 200,
    onSearchInput,
    onClearSearch,
    onTagFilterChange,
    onToggleArchived,
  }: Props = $props();

  const showingArchived = $derived(ats.talentStatusFilter === "archived");
</script>

<!-- Bench Header -->
<div class="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-surface-0 bg-mantle p-4">
  <div>
    <h1 class="text-base font-bold text-text">Global Talent Pool Bench</h1>
    <p class="mt-0.5 text-xs text-subtext-0">
      Manage your agency candidate bench, bulk-ingest PDF resumes, and submit candidates across client requisitions.
    </p>
  </div>

  <div class="flex items-center gap-2">
    <label class="flex cursor-pointer items-center gap-1.5 text-xs text-subtext-0">
      <input type="checkbox" bind:checked={ats.skipReviewOnMultiIngest} />
      Skip review
    </label>
    <button
      type="button"
      disabled={ats.ingesting}
      onclick={() => void ats.openResumeDialog()}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-1 disabled:opacity-50"
    >
      <FileUp class="size-3.5" />
      <span>{ats.ingesting ? "Ingesting..." : "Ingest CVs"}</span>
    </button>
    <button
      type="button"
      onclick={() => ats.openCandidateModal()}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110"
    >
      <UserPlus class="size-3.5" />
      <span>Add Candidate</span>
    </button>
  </div>
</div>

<!-- Search, Source & Tag Filter Dropdowns + Count -->
<div class="flex flex-wrap items-center justify-between gap-2">
  <div class="flex flex-wrap items-center gap-3">
    <div class="relative flex w-72 items-center">
      <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
      <input
        type="text"
        value={ats.searchQuery}
        placeholder='Search CVs, skills... (AND, OR, NOT, "phrase")'
        title='Supports boolean search: AND, OR, NOT, -term, "exact phrase", and ( )'
        oninput={(e) => onSearchInput((e.currentTarget as HTMLInputElement).value)}
        class="w-full rounded-md border border-surface-1 bg-mantle py-1 pr-7 pl-8 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
      />
      {#if ats.searchQuery.trim().length > 0}
        <button
          type="button"
          onclick={onClearSearch}
          class="absolute right-2 cursor-pointer text-overlay-0 hover:text-text"
          aria-label="Clear talent pool search"
        >
          <X class="size-3.5" />
        </button>
      {/if}
    </div>

    <div class="flex items-center gap-2 text-xs text-subtext-0">
      <span>Source</span>
      <Select
        ariaLabel="Filter by source"
        class="w-36"
        value={ats.sourceFilter ?? ""}
        onchange={(v) => void ats.setSourceFilter(v || null)}
        options={[
          { value: "", label: "All Sources" },
          ...availableSources.map((item) => ({ value: item.value, label: item.label })),
        ]}
      />
    </div>

    <div class="flex items-center gap-2 text-xs text-subtext-0">
      <span>Skill / Tag</span>
      <Select
        ariaLabel="Filter by skill or tag"
        class="w-44"
        searchable={ats.tags.length > 6}
        value={tagFilter ?? ""}
        onchange={(v) => onTagFilterChange(v || null)}
        options={[
          { value: "", label: "All Tags" },
          ...ats.tags.map((t) => ({ value: t.name, label: `${t.name} (${t.candidate_count})` })),
        ]}
      />
    </div>

    <button
      type="button"
      onclick={onToggleArchived}
      class={`cursor-pointer rounded-md border px-2.5 py-1 text-xs font-medium transition ${
        showingArchived
          ? "border-yellow/60 bg-yellow/10 text-yellow"
          : "border-surface-1 bg-transparent text-subtext-0 hover:bg-surface-0 hover:text-text"
      }`}
    >
      {showingArchived ? "Active" : "Archived"}
    </button>
  </div>
  <span class="text-xs text-overlay-0">
    Showing {displayedCount} candidate{displayedCount === 1 ? "" : "s"}
    {#if ats.searchQuery.trim()}
      for "{ats.searchQuery.trim()}"
    {/if}
    {#if tagFilterTruncated}
      <span class="text-yellow">
        (filtered locally from first {talentPoolLimit} loaded — use search to narrow)
      </span>
    {/if}
    • Tip: drop PDF, Word, or ZIP files anywhere to ingest
  </span>
</div>
