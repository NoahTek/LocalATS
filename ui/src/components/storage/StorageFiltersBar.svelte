<script lang="ts">
  import { ArrowDown, ArrowUp, Search, X } from "@lucide/svelte";
  import Select from "../Select.svelte";
  import {
    KIND_FILTERS,
    LOCATION_FILTERS,
    SORT_OPTIONS,
    type KindFilter,
    type LocationFilter,
    type SortKey,
  } from "./utils";

  let {
    locationFilter = $bindable(),
    kindFilter = $bindable(),
    searchQuery = $bindable(),
    sortKey = $bindable(),
    sortDir,
    filteredCount,
    totalCount,
    onToggleSortDir,
  }: {
    locationFilter: LocationFilter;
    kindFilter: KindFilter;
    searchQuery: string;
    sortKey: SortKey;
    sortDir: "asc" | "desc";
    filteredCount: number;
    totalCount: number;
    onToggleSortDir: () => void;
  } = $props();
</script>

<div class="flex flex-wrap items-center justify-between gap-3">
  <div class="flex flex-wrap items-center gap-2">
    <div class="inline-flex items-center rounded-md border border-surface-0 bg-mantle p-0.5">
      {#each LOCATION_FILTERS as f (f.value)}
        <button
          type="button"
          onclick={() => (locationFilter = f.value)}
          class={`cursor-pointer rounded px-2.5 py-1 text-xs font-medium transition ${
            locationFilter === f.value
              ? "bg-surface-0 text-text shadow-xs"
              : "text-subtext-0 hover:text-text"
          }`}
        >
          {f.label}
        </button>
      {/each}
    </div>

    {#if locationFilter === "local" || locationFilter === "server"}
      <button
        type="button"
        onclick={() => (locationFilter = "all")}
        aria-label={`Clear ${locationFilter === "local" ? "Local only" : "Server only"} filter`}
        class={`inline-flex cursor-pointer items-center gap-1 rounded-md border px-2 py-1 text-xs font-medium transition ${
          locationFilter === "local"
            ? "border-blue/40 bg-blue/10 text-blue hover:bg-blue/20"
            : "border-mauve/40 bg-mauve/10 text-mauve hover:bg-mauve/20"
        }`}
      >
        <span>{locationFilter === "local" ? "Local only" : "Server only"}</span>
        <X class="size-3" />
      </button>
    {/if}

    <Select
      ariaLabel="Filter by file type"
      bind:value={kindFilter}
      options={KIND_FILTERS}
      class="w-36"
    />

    <div class="relative flex items-center">
      <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
      <input
        type="text"
        bind:value={searchQuery}
        placeholder="Search files or parent..."
        aria-label="Search files by name or parent"
        class="h-[30px] w-48 rounded-md border border-surface-0 bg-mantle pl-8 pr-7 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none sm:w-56"
      />
      {#if searchQuery}
        <button
          type="button"
          aria-label="Clear search"
          onclick={() => (searchQuery = "")}
          class="absolute right-2 cursor-pointer text-overlay-0 hover:text-text"
        >
          <X class="size-3" />
        </button>
      {/if}
    </div>
  </div>

  <div class="flex items-center gap-2">
    <span class="text-xs text-overlay-0">
      {filteredCount} of {totalCount} files
    </span>

    <div class="flex items-center gap-1.5 text-xs text-subtext-0">
      <span>Sort</span>
      <Select
        ariaLabel="Sort files"
        bind:value={sortKey}
        options={SORT_OPTIONS}
        class="w-36"
      />
    </div>

    <button
      type="button"
      onclick={onToggleSortDir}
      title={sortDir === "asc" ? "Ascending order" : "Descending order"}
      aria-label={`Sort direction: ${sortDir === "asc" ? "ascending" : "descending"}`}
      class="inline-flex h-[30px] w-[30px] cursor-pointer items-center justify-center rounded-md border border-surface-0 bg-mantle text-subtext-1 transition hover:border-blue hover:text-blue"
    >
      {#if sortDir === "asc"}
        <ArrowUp class="size-3.5" />
      {:else}
        <ArrowDown class="size-3.5" />
      {/if}
    </button>
  </div>
</div>
