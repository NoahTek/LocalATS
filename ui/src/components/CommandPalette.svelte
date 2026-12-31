<script lang="ts">
  import { Search, X } from "@lucide/svelte";
  import { onMount, tick } from "svelte";
  import { api, type CandidateProfile, type Job } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import { hasOpenModal, isTopModal, popModal, pushModal } from "./Modal.svelte";
  import CommandPaletteResults from "./command-palette/CommandPaletteResults.svelte";
  import {
    LISTBOX_ID,
    buildFlatItems,
    getDialogFocusables,
    getNextCommandIndex,
    matchClients,
    matchJobs,
    matchNav,
    optionId,
    type CommandItem,
  } from "./command-palette/matching";

  let { open = $bindable(false) }: { open?: boolean } = $props();

  let quickQuery = $state("");
  let activeIndex = $state(0);
  let candidateResults = $state<CandidateProfile[]>([]);
  let allJobs = $state<Job[]>([]);
  let hasFetchedJobs = $state(false);
  let loadingCandidates = $state(false);
  let inputEl = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);
  let dialogEl = $state<HTMLDivElement | null>(null);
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

  const matchedJobs = $derived(matchJobs(hasFetchedJobs ? allJobs : ats.jobs, quickQuery));
  const matchedClients = $derived(matchClients(ats.clients, quickQuery));
  const matchedNav = $derived(matchNav(quickQuery));
  const clientNameById = $derived(new Map(ats.clients.map((c) => [c.id, c.name])));
  const flatItems = $derived(
    buildFlatItems({
      candidateResults,
      matchedJobs,
      matchedClients,
      matchedNav,
      clientNameById,
    })
  );

  $effect(() => {
    if (flatItems.length === 0) {
      activeIndex = 0;
    } else if (activeIndex >= flatItems.length) {
      activeIndex = flatItems.length - 1;
    }
  });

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
      const focusables = getDialogFocusables(dialogEl);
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
    const nextIndex = getNextCommandIndex(e.key, activeIndex, flatItems.length);
    if (nextIndex !== null) {
      e.preventDefault();
      activeIndex = nextIndex;
      scrollActiveIntoView();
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
          aria-controls={LISTBOX_ID}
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

      <CommandPaletteResults
        bind:listEl
        {candidateResults}
        {matchedJobs}
        {matchedClients}
        {matchedNav}
        {flatItems}
        {activeIndex}
        {loadingCandidates}
        onSelectItem={selectItem}
        onActiveIndexChange={(index) => (activeIndex = index)}
      />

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
