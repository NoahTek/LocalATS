<script lang="ts">
  import { Search, SlidersHorizontal, X } from "@lucide/svelte";
  import { ats } from "../../lib/state.svelte";
  import Select from "../Select.svelte";

  interface Props {
    effectiveBoardFilter: string;
    minRatingFilter: number;
    hideRejectedStage: boolean;
    hasActiveBoardFilter: boolean;
    totalVisibleCards: number;
    onFilterChange: (value: string) => void;
    onMinRatingChange: (value: number) => void;
    onToggleHideRejected: (checked: boolean) => void;
    onClearFilters: () => void;
    onOpenEditPipeline: () => void;
  }

  let {
    effectiveBoardFilter,
    minRatingFilter,
    hideRejectedStage,
    hasActiveBoardFilter,
    totalVisibleCards,
    onFilterChange,
    onMinRatingChange,
    onToggleHideRejected,
    onClearFilters,
    onOpenEditPipeline,
  }: Props = $props();
</script>

<div class="flex flex-wrap items-center justify-between gap-2.5 border-b border-surface-0 bg-mantle/80 px-4 py-2 text-xs">
  <!-- Client & Job Pickers -->
  <div class="flex flex-wrap items-center gap-1.5">
    <Select
      ariaLabel="Client"
      class="w-44"
      searchable={ats.clients.length > 6}
      value={ats.selectedClientId === null ? "" : String(ats.selectedClientId)}
      onchange={(val) => void ats.selectClient(val === "" ? null : Number(val))}
      options={[
        { value: "", label: "All Clients" },
        ...ats.clients.map((client) => ({ value: String(client.id), label: client.name })),
      ]}
    />

    <Select
      ariaLabel="Job"
      class="w-56"
      searchable={ats.jobs.length > 6}
      value={ats.selectedJobId === null ? "" : String(ats.selectedJobId)}
      onchange={(val) => {
        if (val) void ats.selectJob(Number(val));
      }}
      options={ats.jobs.length === 0
        ? [{ value: "", label: "No Active Jobs" }]
        : ats.jobs.map((job) => {
            const client =
              ats.selectedClientId === null
                ? ats.clients.find((c) => c.id === job.client_id)
                : null;
            return {
              value: String(job.id),
              label: client ? `${client.name} — ${job.title}` : job.title,
            };
          })}
    />
  </div>

  <!-- Search, Ratings & Hide Rejected (center) -->
  <div class="ml-auto flex flex-wrap items-center justify-center gap-2">
    <div class="relative flex items-center">
      <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
      <input
        type="text"
        value={effectiveBoardFilter}
        oninput={(e) => onFilterChange((e.currentTarget as HTMLInputElement).value)}
        placeholder="Filter board cards (name, skill, title)..."
        class="w-64 rounded-md border border-surface-1 bg-base py-1 pl-8 pr-6 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
      />
      {#if effectiveBoardFilter.trim()}
        <button
          type="button"
          onclick={() => onFilterChange("")}
          class="absolute right-1.5 cursor-pointer text-overlay-0 hover:text-text"
          aria-label="Clear board filter"
        >
          <X class="size-3.5" />
        </button>
      {/if}
    </div>

    <Select
      ariaLabel="Minimum rating filter"
      class="w-32"
      value={String(minRatingFilter)}
      onchange={(v) => onMinRatingChange(Number(v))}
      options={[
        { value: "0", label: "All Ratings" },
        { value: "3", label: "★ 3+ Stars" },
        { value: "4", label: "★ 4+ Stars" },
        { value: "5", label: "★ 5 Stars" },
      ]}
    />

    <label class="flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-0 bg-base px-2.5 py-1 text-subtext-1 hover:border-surface-1">
      <input
        type="checkbox"
        checked={hideRejectedStage}
        onchange={(e) => onToggleHideRejected((e.currentTarget as HTMLInputElement).checked)}
      />
      Hide Rejected
    </label>

    {#if hasActiveBoardFilter}
      <button
        type="button"
        onclick={onClearFilters}
        class="cursor-pointer rounded bg-surface-0 px-2 py-1 text-[0.6875rem] font-medium text-blue hover:bg-surface-1"
      >
        Reset Filters
      </button>
    {/if}

    <button
      type="button"
      onclick={onOpenEditPipeline}
      class="ml-auto flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-0 bg-base px-2.5 py-1 text-subtext-1 hover:border-surface-1 hover:text-text"
    >
      <SlidersHorizontal class="h-3.5 w-3.5" />
      Edit Pipeline
    </button>
  </div>

  <!-- Active Card Count (right) -->
  <div class="ml-auto flex justify-end text-right text-[0.6875rem] text-overlay-0">
    {totalVisibleCards} of {ats.boardCards.length} active card{ats.boardCards.length === 1 ? "" : "s"}
  </div>
</div>
