<script lang="ts">
  import { Search, X } from "@lucide/svelte";
  import { ats } from "../lib/state.svelte";

  let searchTimer: ReturnType<typeof setTimeout> | null = null;

  function handleSearchInput(value: string) {
    ats.searchQuery = value;
    if (searchTimer) clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      void ats.refreshTalentPool();
    }, 180);
  }

  function clearSearch() {
    if (searchTimer) clearTimeout(searchTimer);
    ats.searchQuery = "";
    void ats.refreshTalentPool();
  }
</script>

<header class="flex items-center justify-between gap-4 border-b border-surface-0 bg-mantle px-3.5 py-2">
  <!-- Brand -->
  <div class="flex items-center gap-1.5">
    <span class="rounded bg-blue px-1.5 py-0.5 text-[0.6875rem] font-bold tracking-wide text-on-accent">
      ATS
    </span>
    <span class="text-sm font-bold text-text">LocalATS</span>
  </div>

  <!-- FTS5 Search -->
  <div class="relative flex w-full max-w-md items-center">
    <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
    <input
      type="text"
      value={ats.searchQuery}
      placeholder="Search CVs & skills..."
      oninput={(e) => handleSearchInput((e.currentTarget as HTMLInputElement).value)}
      onkeydown={(e) => {
        if (e.key === "Enter") ats.currentTab = "talent_pool";
      }}
      class={`w-full rounded-md border border-surface-1 bg-base py-1 pl-8 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none ${
        ats.searchQuery.trim().length > 0 ? "pr-12" : "pr-3"
      }`}
    />
    {#if ats.searchQuery.trim().length > 0}
      <button
        type="button"
        onclick={() => (ats.currentTab = "talent_pool")}
        class="absolute right-6 cursor-pointer rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] font-semibold text-blue hover:bg-surface-1"
        title="View matches in Talent Pool"
      >
        {ats.talentPool.length}
      </button>
      <button
        type="button"
        onclick={clearSearch}
        class="absolute right-1.5 cursor-pointer text-overlay-0 hover:text-text"
        aria-label="Clear search"
      >
        <X class="size-3.5" />
      </button>
    {/if}
  </div>
</header>
