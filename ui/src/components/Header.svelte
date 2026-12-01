<script lang="ts">
  import { ats, type AppTab } from "../lib/state.svelte";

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

  const tabs: { id: AppTab; label: string }[] = [
    { id: "pipeline", label: "Pipeline (Kanban)" },
    { id: "talent_pool", label: "Talent Pool" },
    { id: "clients", label: "Clients & Jobs" },
  ];
</script>

<header class="flex flex-wrap items-center justify-between gap-3 border-b border-surface-0 bg-mantle px-4 py-2.5">
  <!-- Brand + Client & Job Pickers -->
  <div class="flex flex-wrap items-center gap-2.5">
    <div class="flex items-center gap-1.5 pr-1">
      <span class="rounded bg-blue px-1.5 py-0.5 text-[11px] font-bold tracking-wide text-crust">
        ATS
      </span>
      <span class="text-sm font-bold text-text">LocalATS</span>
    </div>

    <div class="h-4 w-px bg-surface-0"></div>

    <!-- Client Dropdown -->
    <label class="flex items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1 text-xs">
      <span class="text-subtext-1">Client:</span>
      <select
        class="cursor-pointer bg-transparent font-semibold text-blue outline-none"
        value={ats.selectedClientId === null ? "" : String(ats.selectedClientId)}
        onchange={(e) => {
          const val = (e.currentTarget as HTMLSelectElement).value;
          void ats.selectClient(val === "" ? null : Number(val));
        }}
      >
        <option value="" class="bg-base text-text">All Clients</option>
        {#each ats.clients as client (client.id)}
          <option value={String(client.id)} class="bg-base text-text">
            {client.name}
          </option>
        {/each}
      </select>
    </label>

    <!-- Job Requisition Dropdown -->
    <label class="flex items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1 text-xs">
      <span class="text-subtext-1">Job:</span>
      <select
        class="cursor-pointer bg-transparent font-semibold text-green outline-none"
        value={ats.selectedJobId === null ? "" : String(ats.selectedJobId)}
        disabled={ats.jobs.length === 0}
        onchange={(e) => {
          const val = (e.currentTarget as HTMLSelectElement).value;
          if (val) void ats.selectJob(Number(val));
        }}
      >
        {#if ats.jobs.length === 0}
          <option value="" class="bg-base text-overlay-0">No Active Jobs</option>
        {:else}
          {#each ats.jobs as job (job.id)}
            <option value={String(job.id)} class="bg-base text-text">
              {job.title}
            </option>
          {/each}
        {/if}
      </select>
    </label>
  </div>

  <!-- Navigation Tabs -->
  <nav class="flex items-center gap-1.5">
    {#each tabs as tab (tab.id)}
      {@const active = ats.currentTab === tab.id}
      <button
        type="button"
        onclick={() => (ats.currentTab = tab.id)}
        class={`cursor-pointer rounded-md border px-3 py-1 text-xs transition ${
          active
            ? "border-blue bg-surface-1 font-semibold text-rosewater"
            : "border-surface-0 bg-base text-subtext-0 hover:border-surface-1 hover:text-text"
        }`}
      >
        {tab.label}
      </button>
    {/each}
  </nav>

  <!-- FTS5 Search & Ingest Action -->
  <div class="flex items-center gap-2.5">
    <div class="relative flex items-center">
      <input
        type="text"
        value={ats.searchQuery}
        placeholder="Search CVs, skills, notes (FTS5)..."
        oninput={(e) => handleSearchInput((e.currentTarget as HTMLInputElement).value)}
        onkeydown={(e) => {
          if (e.key === "Enter") ats.currentTab = "talent_pool";
        }}
        class="w-60 rounded-md border border-surface-1 bg-base py-1 pl-3 pr-14 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
      />
      {#if ats.searchQuery.trim().length > 0}
        <button
          type="button"
          onclick={() => (ats.currentTab = "talent_pool")}
          class="absolute right-6 cursor-pointer rounded bg-surface-0 px-1.5 py-0.5 text-[10px] font-semibold text-blue hover:bg-surface-1"
          title="View matches in Talent Pool"
        >
          {ats.talentPool.length}
        </button>
        <button
          type="button"
          onclick={clearSearch}
          class="absolute right-1.5 cursor-pointer text-xs text-overlay-0 hover:text-text"
          aria-label="Clear search"
        >
          ✕
        </button>
      {/if}
    </div>

    <button
      type="button"
      disabled={ats.ingesting}
      onclick={() => void ats.openResumeDialog()}
      class="cursor-pointer rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-crust transition hover:brightness-110 disabled:opacity-50"
    >
      {ats.ingesting ? "Ingesting..." : "+ Ingest CVs"}
    </button>
  </div>
</header>
