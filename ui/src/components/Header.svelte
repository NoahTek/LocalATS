<script lang="ts">
  import { BriefcaseBusiness, Building2, PanelLeftOpen, PanelRightOpen, Search, UserRound, X } from "@lucide/svelte";
  import { onMount } from "svelte";
  import { api, type CandidateProfile, type Client, type Job } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import BrandLogo from "./BrandLogo.svelte";

  type QuickJumpItem =
    | { kind: "candidate"; id: number; label: string; sub: string }
    | { kind: "job"; id: number; label: string; sub: string }
    | { kind: "client"; id: number; label: string; sub: string };

  let quickQuery = $state("");
  let isOpen = $state(false);
  let activeIndex = $state(0);
  let candidateResults = $state<CandidateProfile[]>([]);
  let allJobs = $state<Job[]>([]);
  let hasFetchedJobs = $state(false);
  let loadingCandidates = $state(false);
  let inputEl: HTMLInputElement | null = null;
  let containerEl: HTMLDivElement | null = null;
  let searchTimer: ReturnType<typeof setTimeout> | null = null;
  let requestSeq = 0;
  let jobsRequestSeq = 0;

  async function refreshQuickJumpJobs() {
    const seq = ++jobsRequestSeq;
    try {
      const jobs = await api.listJobs(null);
      if (seq === jobsRequestSeq) {
        allJobs = jobs;
        hasFetchedJobs = true;
      }
    } catch {
      if (seq === jobsRequestSeq && !hasFetchedJobs) {
        // Fall back to currently loaded client jobs if initial global fetch fails
        allJobs = ats.jobs;
      }
    }
  }

  function handleInput(value: string) {
    quickQuery = value;
    activeIndex = 0;
    const trimmed = value.trim();
    if (!trimmed) {
      if (searchTimer) clearTimeout(searchTimer);
      candidateResults = [];
      loadingCandidates = false;
      isOpen = false;
      return;
    }

    isOpen = true;
    void refreshQuickJumpJobs();

    if (searchTimer) clearTimeout(searchTimer);
    const seq = ++requestSeq;
    loadingCandidates = true;
    searchTimer = setTimeout(async () => {
      try {
        const res = await api.queryTalentPool(trimmed, null, 6);
        if (seq === requestSeq) {
          candidateResults = res;
        }
      } catch {
        if (seq === requestSeq) {
          candidateResults = [];
        }
      } finally {
        if (seq === requestSeq) {
          loadingCandidates = false;
        }
      }
    }, 150);
  }

  const matchedJobs = $derived.by(() => {
    const q = quickQuery.trim().toLowerCase();
    if (!q) return [] as Job[];
    const source = hasFetchedJobs ? allJobs : ats.jobs;
    return source
      .filter(
        (j) =>
          j.title.toLowerCase().includes(q) ||
          (j.location && j.location.toLowerCase().includes(q)) ||
          j.status.toLowerCase().includes(q)
      )
      .slice(0, 5);
  });

  const matchedClients = $derived.by(() => {
    const q = quickQuery.trim().toLowerCase();
    if (!q) return [] as Client[];
    return ats.clients
      .filter(
        (c) =>
          c.name.toLowerCase().includes(q) ||
          (c.contact_email && c.contact_email.toLowerCase().includes(q)) ||
          (c.contact_name && c.contact_name.toLowerCase().includes(q))
      )
      .slice(0, 5);
  });

  const clientNameById = $derived(
    new Map(ats.clients.map((c) => [c.id, c.name]))
  );

  const flatItems = $derived.by((): QuickJumpItem[] => {
    const items: QuickJumpItem[] = [];
    for (const c of candidateResults) {
      const name = `${c.first_name} ${c.last_name}`.trim() || c.email || `Candidate #${c.id}`;
      const sub = [c.current_title, c.current_company].filter(Boolean).join(" @ ") || c.email || "";
      items.push({ kind: "candidate", id: c.id, label: name, sub });
    }
    for (const j of matchedJobs) {
      const clientName = clientNameById.get(j.client_id) ?? "";
      const sub = [clientName, j.location, j.status].filter(Boolean).join(" • ");
      items.push({ kind: "job", id: j.id, label: j.title, sub });
    }
    for (const cl of matchedClients) {
      const sub = [cl.contact_name, cl.contact_email, cl.status].filter(Boolean).join(" • ");
      items.push({ kind: "client", id: cl.id, label: cl.name, sub });
    }
    return items;
  });

  function selectItem(item: QuickJumpItem) {
    isOpen = false;
    quickQuery = "";
    candidateResults = [];
    inputEl?.blur();
    if (item.kind === "candidate") {
      void ats.openCandidateTab(item.id, { focus: true });
    } else if (item.kind === "job") {
      void ats.openJobTab(item.id, { focus: true });
    } else {
      void ats.openClientTab(item.id, { focus: true });
    }
  }

  function clearQuickJump() {
    if (searchTimer) clearTimeout(searchTimer);
    quickQuery = "";
    candidateResults = [];
    loadingCandidates = false;
    isOpen = false;
  }

  function handleKeydown(e: KeyboardEvent) {
    if (!isOpen && (e.key === "ArrowDown" || e.key === "Enter") && quickQuery.trim()) {
      isOpen = true;
      return;
    }
    if (!isOpen) return;

    if (e.key === "Escape") {
      e.preventDefault();
      isOpen = false;
      inputEl?.blur();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = (activeIndex + 1) % flatItems.length;
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = (activeIndex - 1 + flatItems.length) % flatItems.length;
      }
    } else if (e.key === "Enter" && flatItems.length > 0) {
      e.preventDefault();
      const target = flatItems[activeIndex] ?? flatItems[0];
      if (target) selectItem(target);
    }
  }

  onMount(() => {
    const onGlobalKeydown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        inputEl?.focus();
        inputEl?.select();
        void refreshQuickJumpJobs();
        if (quickQuery.trim()) isOpen = true;
      }
    };
    const onPointerDown = (e: PointerEvent) => {
      if (containerEl && !containerEl.contains(e.target as Node)) {
        isOpen = false;
      }
    };
    window.addEventListener("keydown", onGlobalKeydown);
    window.addEventListener("pointerdown", onPointerDown);
    return () => {
      if (searchTimer) clearTimeout(searchTimer);
      window.removeEventListener("keydown", onGlobalKeydown);
      window.removeEventListener("pointerdown", onPointerDown);
    };
  });
</script>

<header class="flex items-center justify-between gap-2 border-b border-surface-0 bg-mantle px-3 py-2 sm:gap-4 sm:px-3.5">
  <!-- Brand & Mobile Sidebar Toggle -->
  <div class="flex shrink-0 items-center gap-1.5">
    <button
      type="button"
      onclick={() => ats.toggleSidebar()}
      class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue sm:hidden"
      title="Toggle navigation"
      aria-label="Toggle navigation"
    >
      <PanelLeftOpen class="size-4" />
    </button>
    <BrandLogo class="size-6 shrink-0 text-blue" />
    <span class="hidden text-sm font-bold text-text sm:inline">LocalATS</span>
  </div>

  <!-- Global Quick-Jump -->
  <div bind:this={containerEl} class="relative flex min-w-0 flex-1 max-w-md items-center">
    <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
    <input
      bind:this={inputEl}
      type="text"
      value={quickQuery}
      placeholder="Quick jump to candidates, jobs, clients... (Ctrl+K)"
      aria-label="Quick jump search"
      onfocus={() => {
        void refreshQuickJumpJobs();
        if (quickQuery.trim()) isOpen = true;
      }}
      oninput={(e) => handleInput((e.currentTarget as HTMLInputElement).value)}
      onkeydown={handleKeydown}
      class="w-full rounded-md border border-surface-1 bg-base py-1 pr-7 pl-8 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    {#if quickQuery.trim().length > 0}
      <button
        type="button"
        onclick={clearQuickJump}
        class="absolute right-2 cursor-pointer text-overlay-0 hover:text-text"
        aria-label="Clear quick jump"
      >
        <X class="size-3.5" />
      </button>
    {/if}

    {#if isOpen && quickQuery.trim().length > 0}
      <div class="absolute top-full right-0 left-0 z-50 mt-1.5 max-h-96 overflow-y-auto rounded-lg border border-surface-1 bg-mantle p-1.5 shadow-xl">
        {#if flatItems.length === 0}
          <div class="px-3 py-4 text-center text-xs text-overlay-0">
            {loadingCandidates ? "Searching..." : "No matching candidates, jobs, or clients."}
          </div>
        {:else}
          {@const candidateOffset = 0}
          {@const jobOffset = candidateResults.length}
          {@const clientOffset = candidateResults.length + matchedJobs.length}

          {#if candidateResults.length > 0}
            <div class="px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Candidates
            </div>
            {#each candidateResults as c, idx (c.id)}
              {@const item = flatItems[candidateOffset + idx]}
              {@const active = activeIndex === candidateOffset + idx}
              <button
                type="button"
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = candidateOffset + idx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <UserRound class="size-3.5 shrink-0 text-blue" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
              </button>
            {/each}
          {/if}

          {#if matchedJobs.length > 0}
            <div class="mt-1 px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Jobs
            </div>
            {#each matchedJobs as j, idx (j.id)}
              {@const item = flatItems[jobOffset + idx]}
              {@const active = activeIndex === jobOffset + idx}
              <button
                type="button"
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = jobOffset + idx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <BriefcaseBusiness class="size-3.5 shrink-0 text-green" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
              </button>
            {/each}
          {/if}

          {#if matchedClients.length > 0}
            <div class="mt-1 px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Clients
            </div>
            {#each matchedClients as cl, idx (cl.id)}
              {@const item = flatItems[clientOffset + idx]}
              {@const active = activeIndex === clientOffset + idx}
              <button
                type="button"
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = clientOffset + idx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <Building2 class="size-3.5 shrink-0 text-mauve" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
              </button>
            {/each}
          {/if}
        {/if}
      </div>
    {/if}
  </div>

  <!-- Mobile Inspector Toggle -->
  <button
    type="button"
    onclick={() => ats.toggleInspector()}
    class="shrink-0 cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue sm:hidden"
    title="Toggle inspector"
    aria-label="Toggle inspector"
  >
    <PanelRightOpen class="size-4" />
  </button>
</header>
