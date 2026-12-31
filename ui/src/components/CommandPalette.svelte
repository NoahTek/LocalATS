<script lang="ts">
  import {
    BriefcaseBusiness,
    Building2,
    Calendar,
    CornerDownLeft,
    HardDrive,
    Kanban,
    LayoutDashboard,
    Search,
    Settings,
    UserRound,
    Users,
    X,
  } from "@lucide/svelte";
  import { onMount, tick } from "svelte";
  import { api, type CandidateProfile, type Client, type Job } from "../lib/api";
  import { ats, type AppTab } from "../lib/state.svelte";
  import { hasOpenModal, isTopModal, popModal, pushModal } from "./Modal.svelte";

  type CommandItem =
    | { kind: "candidate"; id: string; label: string; sub: string }
    | { kind: "job"; id: string; label: string; sub: string }
    | { kind: "client"; id: string; label: string; sub: string }
    | { kind: "nav"; tab: AppTab; label: string; sub: string };

  let { open = $bindable(false) }: { open?: boolean } = $props();

  const navItems: { tab: AppTab; label: string; sub: string }[] = [
    { tab: "overview", label: "Overview", sub: "Go to dashboard" },
    { tab: "pipeline", label: "Pipeline", sub: "Go to Kanban board" },
    { tab: "calendar", label: "Calendar", sub: "Go to schedule" },
    { tab: "talent_pool", label: "Talent Pool", sub: "Go to global bench" },
    { tab: "clients", label: "Clients & Jobs", sub: "Go to client accounts" },
    { tab: "storage", label: "Storage", sub: "Go to file storage" },
    { tab: "settings", label: "Settings", sub: "Go to preferences" },
  ];

  let quickQuery = $state("");
  let activeIndex = $state(0);
  let candidateResults = $state<CandidateProfile[]>([]);
  let allJobs = $state<Job[]>([]);
  let hasFetchedJobs = $state(false);
  let loadingCandidates = $state(false);
  let inputEl = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);
  let dialogEl = $state<HTMLDivElement | null>(null);
  const listboxId = "command-palette-listbox";
  let searchTimer: ReturnType<typeof setTimeout> | null = null;
  let requestSeq = 0;
  let jobsRequestSeq = 0;
  let paletteModalId: symbol | null = null;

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
        allJobs = ats.jobs;
      }
    }
  }

  function resetState() {
    if (searchTimer) clearTimeout(searchTimer);
    requestSeq++;
    quickQuery = "";
    candidateResults = [];
    loadingCandidates = false;
    activeIndex = 0;
  }

  function close() {
    open = false;
    resetState();
  }

  $effect(() => {
    if (open) {
      const modalId = Symbol("command-palette");
      paletteModalId = modalId;
      pushModal(modalId);
      const target =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      activeIndex = 0;
      void refreshQuickJumpJobs();
      void tick().then(() => {
        inputEl?.focus();
        inputEl?.select();
      });
      return () => {
        popModal(modalId);
        if (paletteModalId === modalId) paletteModalId = null;
        if (target && target.isConnected && typeof target.focus === "function") {
          void tick().then(() => {
            if (target.isConnected) target.focus();
          });
        }
      };
    }
  });

  function handleInput(value: string) {
    quickQuery = value;
    activeIndex = 0;
    const trimmed = value.trim();
    if (!trimmed) {
      if (searchTimer) clearTimeout(searchTimer);
      candidateResults = [];
      loadingCandidates = false;
      return;
    }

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

  const matchedNav = $derived.by(() => {
    const q = quickQuery.trim().toLowerCase();
    if (!q) return navItems;
    return navItems.filter(
      (n) =>
        n.label.toLowerCase().includes(q) ||
        n.sub.toLowerCase().includes(q)
    );
  });

  const clientNameById = $derived(
    new Map(ats.clients.map((c) => [c.id, c.name]))
  );

  const flatItems = $derived.by((): CommandItem[] => {
    const items: CommandItem[] = [];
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
    for (const n of matchedNav) {
      items.push({ kind: "nav", tab: n.tab, label: n.label, sub: n.sub });
    }
    return items;
  });

  $effect(() => {
    if (flatItems.length === 0) {
      activeIndex = 0;
    } else if (activeIndex >= flatItems.length) {
      activeIndex = flatItems.length - 1;
    }
  });

  function optionId(item: CommandItem): string {
    if (item.kind === "nav") return `command-palette-option-nav-${item.tab}`;
    return `command-palette-option-${item.kind}-${item.id}`;
  }

  const activeOptionId = $derived(
    flatItems[activeIndex] ? optionId(flatItems[activeIndex]) : undefined
  );

  function selectItem(item: CommandItem) {
    close();
    if (item.kind === "candidate") {
      void ats.openCandidateTab(item.id, { focus: true });
    } else if (item.kind === "job") {
      void ats.openJobTab(item.id, { focus: true });
    } else if (item.kind === "client") {
      void ats.openClientTab(item.id, { focus: true });
    } else {
      ats.selectTab(item.tab);
    }
  }

  function scrollActiveIntoView() {
    void tick().then(() => {
      const activeEl = listEl?.querySelector(`[data-command-index="${activeIndex}"]`);
      if (activeEl instanceof HTMLElement) {
        activeEl.scrollIntoView({ block: "nearest" });
      }
    });
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      if (paletteModalId && !isTopModal(paletteModalId)) return;
      e.preventDefault();
      e.stopPropagation();
      close();
      return;
    }
    if (e.key === "Tab") {
      if (!dialogEl) return;
      const focusables = Array.from(
        dialogEl.querySelectorAll<HTMLElement>(
          'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
        )
      ).filter((el) => el.offsetParent !== null || el.getClientRects().length > 0);
      if (focusables.length === 0) {
        e.preventDefault();
        return;
      }
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const current = document.activeElement;
      if (e.shiftKey) {
        if (!current || current === first || !dialogEl.contains(current)) {
          e.preventDefault();
          last.focus();
        }
      } else if (!current || current === last || !dialogEl.contains(current)) {
        e.preventDefault();
        first.focus();
      }
      return;
    }
    if (e.target !== inputEl && e.target !== e.currentTarget) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = (activeIndex + 1) % flatItems.length;
        scrollActiveIntoView();
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = (activeIndex - 1 + flatItems.length) % flatItems.length;
        scrollActiveIntoView();
      }
    } else if (e.key === "Home") {
      e.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = 0;
        scrollActiveIntoView();
      }
    } else if (e.key === "End") {
      e.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = flatItems.length - 1;
        scrollActiveIntoView();
      }
    } else if (e.key === "Enter" && flatItems.length > 0) {
      e.preventDefault();
      const target = flatItems[activeIndex] ?? flatItems[0];
      if (target) selectItem(target);
    }
  }

  onMount(() => {
    const onGlobalKeydown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && open && paletteModalId && isTopModal(paletteModalId)) {
        e.preventDefault();
        close();
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        if (open) {
          if (!paletteModalId || isTopModal(paletteModalId)) {
            e.preventDefault();
            close();
          }
        } else if (!hasOpenModal()) {
          e.preventDefault();
          open = true;
        }
      }
    };
    window.addEventListener("keydown", onGlobalKeydown);
    return () => {
      if (searchTimer) clearTimeout(searchTimer);
      window.removeEventListener("keydown", onGlobalKeydown);
    };
  });
</script>

{#if open}
  <div
    class="fixed inset-0 z-50 flex items-start justify-center bg-black/55 px-4 pt-[12vh] backdrop-blur-[2px]"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) close();
    }}
  >
    <div
      bind:this={dialogEl}
      role="dialog"
      aria-modal="true"
      aria-label="Quick jump search"
      tabindex="-1"
      onkeydown={handleKeydown}
      class="flex w-full max-w-xl flex-col overflow-hidden rounded-xl border border-surface-1 bg-mantle shadow-2xl"
    >
      <!-- Search Input -->
      <div class="flex items-center gap-2.5 border-b border-surface-0 px-3.5 py-3">
        <Search class="size-4 shrink-0 text-blue" />
        <input
          bind:this={inputEl}
          type="text"
          role="combobox"
          aria-expanded="true"
          aria-autocomplete="list"
          aria-controls={listboxId}
          aria-activedescendant={activeOptionId}
          value={quickQuery}
          placeholder="Search candidates, jobs, clients, or jump to a view..."
          aria-label="Quick jump search"
          oninput={(e) => handleInput((e.currentTarget as HTMLInputElement).value)}
          class="min-w-0 flex-1 bg-transparent text-sm text-text placeholder:text-overlay-0 focus:outline-none"
        />
        {#if quickQuery.trim().length > 0}
          <button
            type="button"
            onclick={() => {
              resetState();
              inputEl?.focus();
            }}
            class="cursor-pointer rounded p-0.5 text-overlay-0 transition hover:bg-surface-0 hover:text-text"
            aria-label="Clear quick jump"
          >
            <X class="size-3.5" />
          </button>
        {/if}
        <button
          type="button"
          onclick={close}
          class="cursor-pointer rounded border border-surface-1 bg-base px-1.5 py-0.5 text-[0.625rem] font-medium text-overlay-0 transition hover:text-text"
          aria-label="Close search"
        >
          Esc
        </button>
      </div>

      <!-- Live status announcement for screen readers -->
      <div class="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {#if loadingCandidates}
          Searching...
        {:else if quickQuery.trim().length > 0}
          {flatItems.length} result{flatItems.length === 1 ? "" : "s"} found.
        {/if}
      </div>

      <!-- Results List -->
      <div
        bind:this={listEl}
        id={listboxId}
        role="listbox"
        aria-label="Quick jump results"
        class="max-h-[55vh] overflow-y-auto p-2"
      >
        {#if flatItems.length === 0}
          <div class="px-3 py-8 text-center text-xs text-overlay-0">
            {loadingCandidates ? "Searching..." : "No matching candidates, jobs, clients, or views."}
          </div>
        {:else}
          {@const candidateOffset = 0}
          {@const jobOffset = candidateResults.length}
          {@const clientOffset = candidateResults.length + matchedJobs.length}
          {@const navOffset = candidateResults.length + matchedJobs.length + matchedClients.length}

          {#if candidateResults.length > 0}
            <div role="presentation" class="px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Candidates
            </div>
            {#each candidateResults as c, idx (c.id)}
              {@const globalIdx = candidateOffset + idx}
              {@const item = flatItems[globalIdx]}
              {@const active = activeIndex === globalIdx}
              <button
                type="button"
                id={optionId(item)}
                role="option"
                aria-selected={active}
                tabindex="-1"
                data-command-index={globalIdx}
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = globalIdx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <UserRound class="size-4 shrink-0 text-blue" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
                {#if active}
                  <CornerDownLeft class="size-3.5 shrink-0 text-overlay-0" />
                {/if}
              </button>
            {/each}
          {/if}

          {#if matchedJobs.length > 0}
            <div role="presentation" class="mt-1.5 px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Jobs
            </div>
            {#each matchedJobs as j, idx (j.id)}
              {@const globalIdx = jobOffset + idx}
              {@const item = flatItems[globalIdx]}
              {@const active = activeIndex === globalIdx}
              <button
                type="button"
                id={optionId(item)}
                role="option"
                aria-selected={active}
                tabindex="-1"
                data-command-index={globalIdx}
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = globalIdx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <BriefcaseBusiness class="size-4 shrink-0 text-green" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
                {#if active}
                  <CornerDownLeft class="size-3.5 shrink-0 text-overlay-0" />
                {/if}
              </button>
            {/each}
          {/if}

          {#if matchedClients.length > 0}
            <div role="presentation" class="mt-1.5 px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Clients
            </div>
            {#each matchedClients as cl, idx (cl.id)}
              {@const globalIdx = clientOffset + idx}
              {@const item = flatItems[globalIdx]}
              {@const active = activeIndex === globalIdx}
              <button
                type="button"
                id={optionId(item)}
                role="option"
                aria-selected={active}
                tabindex="-1"
                data-command-index={globalIdx}
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = globalIdx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <Building2 class="size-4 shrink-0 text-mauve" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
                {#if active}
                  <CornerDownLeft class="size-3.5 shrink-0 text-overlay-0" />
                {/if}
              </button>
            {/each}
          {/if}

          {#if matchedNav.length > 0}
            <div role="presentation" class={`${candidateResults.length > 0 || matchedJobs.length > 0 || matchedClients.length > 0 ? "mt-1.5 " : ""}px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase`}>
              Navigation
            </div>
            {#each matchedNav as n, idx (n.tab)}
              {@const globalIdx = navOffset + idx}
              {@const item = flatItems[globalIdx]}
              {@const active = activeIndex === globalIdx}
              <button
                type="button"
                id={optionId(item)}
                role="option"
                aria-selected={active}
                tabindex="-1"
                data-command-index={globalIdx}
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = globalIdx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                {#if n.tab === "overview"}
                  <LayoutDashboard class="size-4 shrink-0 text-subtext-0" />
                {:else if n.tab === "pipeline"}
                  <Kanban class="size-4 shrink-0 text-subtext-0" />
                {:else if n.tab === "calendar"}
                  <Calendar class="size-4 shrink-0 text-subtext-0" />
                {:else if n.tab === "talent_pool"}
                  <Users class="size-4 shrink-0 text-subtext-0" />
                {:else if n.tab === "clients"}
                  <Building2 class="size-4 shrink-0 text-subtext-0" />
                {:else if n.tab === "storage"}
                  <HardDrive class="size-4 shrink-0 text-subtext-0" />
                {:else}
                  <Settings class="size-4 shrink-0 text-subtext-0" />
                {/if}
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                </div>
                {#if active}
                  <CornerDownLeft class="size-3.5 shrink-0 text-overlay-0" />
                {/if}
              </button>
            {/each}
          {/if}
        {/if}
      </div>

      <!-- Footer Hints -->
      <div class="flex items-center justify-between border-t border-surface-0 bg-base/50 px-3.5 py-2 text-[0.6875rem] text-overlay-0">
        <div class="flex items-center gap-3">
          <span class="inline-flex items-center gap-1">
            <kbd class="rounded border border-surface-1 bg-mantle px-1 py-0.5 text-[0.625rem]">↑↓</kbd>
            Navigate
          </span>
          <span class="inline-flex items-center gap-1">
            <kbd class="rounded border border-surface-1 bg-mantle px-1 py-0.5 text-[0.625rem]">↵</kbd>
            Open
          </span>
          <span class="inline-flex items-center gap-1">
            <kbd class="rounded border border-surface-1 bg-mantle px-1 py-0.5 text-[0.625rem]">Esc</kbd>
            Close
          </span>
        </div>
        {#if loadingCandidates}
          <span>Searching...</span>
        {/if}
      </div>
    </div>
  </div>
{/if}
