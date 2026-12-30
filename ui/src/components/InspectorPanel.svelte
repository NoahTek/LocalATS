<script lang="ts">
  import { onDestroy } from "svelte";
  import {
    BriefcaseBusiness,
    Building2,
    Calendar,
    Maximize2,
    Minimize2,
    PanelRightClose,
    PanelRightOpen,
    RotateCcw,
    UserRound,
    X,
  } from "@lucide/svelte";
  import { ats, type InspectorEntity } from "../lib/state.svelte";
  import ClientInspector from "./ClientInspector.svelte";
  import EventInspector from "./EventInspector.svelte";
  import JobInspector from "./JobInspector.svelte";
  import TalentInspector from "./TalentInspector.svelte";

  const DEFAULT_WIDTH = 384;
  const MIN_WIDTH = 320;
  const MAX_WIDTH = 720;
  const RESIZE_STEP = 16;
  const RESIZE_STEP_LARGE = 48;

  let inspectorWidth = $state(DEFAULT_WIDTH);
  let isResizing = $state(false);
  let cleanupResize: (() => void) | null = null;

  function clampWidth(width: number): number {
    return Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width));
  }

  function handleResizeKeyDown(e: KeyboardEvent) {
    const step = e.shiftKey ? RESIZE_STEP_LARGE : RESIZE_STEP;
    if (e.key === "ArrowLeft") {
      e.preventDefault();
      inspectorWidth = clampWidth(inspectorWidth + step);
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      inspectorWidth = clampWidth(inspectorWidth - step);
    } else if (e.key === "Home") {
      e.preventDefault();
      inspectorWidth = MIN_WIDTH;
    } else if (e.key === "End") {
      e.preventDefault();
      inspectorWidth = MAX_WIDTH;
    }
  }

  function startResize(e: PointerEvent) {
    if (e.button !== 0 && e.pointerType === "mouse") return;
    e.preventDefault();
    cleanupResize?.();
    const handle = e.currentTarget as HTMLElement | null;
    const pointerId = e.pointerId;
    try {
      handle?.setPointerCapture?.(pointerId);
    } catch {
      // Ignore environments that do not support pointer capture
    }
    isResizing = true;
    const startX = e.clientX;
    const startWidth = inspectorWidth;

    const onMove = (moveEvent: PointerEvent) => {
      if (moveEvent.pointerId !== pointerId) return;
      const delta = startX - moveEvent.clientX;
      inspectorWidth = clampWidth(startWidth + delta);
    };

    const stopResize = (endEvent?: PointerEvent) => {
      if (endEvent && endEvent.pointerId !== pointerId) return;
      isResizing = false;
      try {
        if (handle?.hasPointerCapture?.(pointerId)) {
          handle.releasePointerCapture(pointerId);
        }
      } catch {
        // Ignore environments that do not support pointer capture
      }
      handle?.removeEventListener("lostpointercapture", stopResize);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", stopResize);
      window.removeEventListener("pointercancel", stopResize);
      cleanupResize = null;
    };

    cleanupResize = () => stopResize();
    handle?.addEventListener("lostpointercapture", stopResize);
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", stopResize);
    window.addEventListener("pointercancel", stopResize);
  }

  function handleTablistKeydown(e: KeyboardEvent) {
    if (
      e.key !== "ArrowLeft" &&
      e.key !== "ArrowRight" &&
      e.key !== "Home" &&
      e.key !== "End"
    ) {
      return;
    }
    const tablist = e.currentTarget as HTMLElement | null;
    const tabs = Array.from(
      tablist?.querySelectorAll<HTMLButtonElement>('[role="tab"]:not([disabled])') ?? []
    );
    if (tabs.length === 0) return;
    const currentIndex = tabs.indexOf(document.activeElement as HTMLButtonElement);
    if (currentIndex === -1) return;
    e.preventDefault();
    let nextIndex = currentIndex;
    if (e.key === "ArrowRight") {
      nextIndex = (currentIndex + 1) % tabs.length;
    } else if (e.key === "ArrowLeft") {
      nextIndex = (currentIndex - 1 + tabs.length) % tabs.length;
    } else if (e.key === "Home") {
      nextIndex = 0;
    } else if (e.key === "End") {
      nextIndex = tabs.length - 1;
    }
    tabs[nextIndex]?.focus();
  }

  onDestroy(() => {
    cleanupResize?.();
  });

  const visibleCategories = $derived.by(() => {
    const items: { id: InspectorEntity; label: string; count: number }[] = [];
    if (ats.openTalentIds.length > 0) {
      items.push({ id: "talent", label: "Talent", count: ats.openTalentIds.length });
    }
    if (ats.openJobIds.length > 0) {
      items.push({ id: "job", label: "Job", count: ats.openJobIds.length });
    }
    if (ats.openClientIds.length > 0) {
      items.push({ id: "client", label: "Client", count: ats.openClientIds.length });
    }
    if (ats.openEventIds.length > 0) {
      items.push({ id: "event", label: "Event", count: ats.openEventIds.length });
    }
    return items;
  });

  function candidateTabLabel(id: string): string {
    const cached = ats.candidateDetailsCache[id]?.profile;
    if (cached) return `${cached.first_name} ${cached.last_name}`.trim();
    const pool = ats.talentPool.find((c) => c.id === id);
    if (pool) return `${pool.first_name} ${pool.last_name}`.trim();
    const card = ats.boardCards.find((c) => c.candidate_profile_id === id);
    return card?.full_name ?? `Candidate #${id}`;
  }

  function jobTabLabel(id: string): string {
    return (
      ats.allJobsCache[id]?.title ??
      ats.jobs.find((j) => j.id === id)?.title ??
      `Job #${id}`
    );
  }

  function clientTabLabel(id: string): string {
    return ats.clients.find((c) => c.id === id)?.name ?? `Client #${id}`;
  }

  function eventTabLabel(id: string): string {
    return ats.eventCache[id]?.title ?? `Event #${id}`;
  }

  function handleHorizontalWheel(e: WheelEvent) {
    if (e.deltaY !== 0 && e.deltaX === 0) {
      e.preventDefault();
      (e.currentTarget as HTMLElement).scrollLeft += e.deltaY;
    }
  }

  interface InspectorTabItem {
    id: string;
    label: string;
    active: boolean;
    open: () => void;
    close: () => void;
  }

  const activeEntityTabs = $derived.by((): InspectorTabItem[] => {
    if (ats.inspectorEntity === "talent") {
      return ats.openTalentIds.map((id) => ({
        id,
        label: candidateTabLabel(id),
        active: ats.selectedCandidateId === id,
        open: () => void ats.openCandidateTab(id, { focus: true }),
        close: () => ats.closeCandidateTab(id),
      }));
    }
    if (ats.inspectorEntity === "job") {
      return ats.openJobIds.map((id) => ({
        id,
        label: jobTabLabel(id),
        active: ats.inspectedJobId === id,
        open: () => void ats.openJobTab(id, { focus: true }),
        close: () => ats.closeJobTab(id),
      }));
    }
    if (ats.inspectorEntity === "client") {
      return ats.openClientIds.map((id) => ({
        id,
        label: clientTabLabel(id),
        active: ats.inspectedClientId === id,
        open: () => void ats.openClientTab(id, { focus: true }),
        close: () => ats.closeClientTab(id),
      }));
    }
    if (ats.inspectorEntity === "event") {
      return ats.openEventIds.map((id) => ({
        id,
        label: eventTabLabel(id),
        active: ats.inspectedEventId === id,
        open: () => {
          const ev = ats.eventCache[id];
          if (ev) ats.openEventTab(ev, { focus: true });
        },
        close: () => ats.closeEventTab(id),
      }));
    }
    return [];
  });
</script>

{#if ats.inspectorCollapsed}
  <aside class="hidden h-full w-9 shrink-0 flex-col items-center border-l border-surface-0 bg-mantle py-3 sm:flex">
    {#if visibleCategories.length > 0}
      <div class="flex flex-col items-center gap-1.5">
        {#each visibleCategories as cat (cat.id)}
          {@const active = ats.inspectorEntity === cat.id}
          <div
            class={`group flex flex-col items-center gap-0.5 rounded border px-1 py-1 text-[0.625rem] font-semibold transition ${
              active
                ? "border-blue bg-surface-0 text-blue"
                : "border-transparent text-subtext-0 hover:border-surface-1 hover:bg-base hover:text-text"
            }`}
          >
            <button
              type="button"
              onclick={() => {
                ats.inspectorEntity = cat.id;
              }}
              class="cursor-pointer rounded p-0.5"
              title={`${cat.label} (${cat.count} open)`}
              aria-label={`Open ${cat.label} inspector (${cat.count} open)`}
            >
              {#if cat.id === "talent"}
                <UserRound class="size-3" />
              {:else if cat.id === "job"}
                <BriefcaseBusiness class="size-3" />
              {:else if cat.id === "client"}
                <Building2 class="size-3" />
              {:else}
                <Calendar class="size-3" />
              {/if}
            </button>
            <span class="relative inline-flex h-3.5 min-w-3.5 items-center justify-center">
              <button
                type="button"
                onclick={() => ats.closeAllTabs(cat.id)}
                class="peer pointer-events-none absolute inset-0 inline-flex cursor-pointer items-center justify-center rounded-full text-overlay-0 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100 hover:bg-mantle hover:text-red focus-visible:pointer-events-auto focus-visible:opacity-100"
                title={`Close all ${cat.label} tabs`}
                aria-label={`Close all ${cat.label} tabs`}
              >
                <X class="size-2.5" />
              </button>
              <span
                class="pointer-events-none leading-none transition-opacity group-hover:opacity-0 group-focus-within:opacity-0 peer-focus-visible:opacity-0"
              >
                {cat.count}
              </span>
            </span>
          </div>
        {/each}
      </div>
    {/if}

    {#if ats.showCollapsedInspectorTabs && activeEntityTabs.length > 0}
      <div class="my-2.5 h-px w-5 shrink-0 bg-surface-0"></div>
      <div class="flex min-h-0 w-full flex-1 flex-col items-center gap-2 overflow-y-auto py-0.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        {#each activeEntityTabs as tab (tab.id)}
          <div class="group relative flex w-full shrink-0 items-center justify-center rounded py-1">
            <button
              type="button"
              onclick={() => tab.open()}
              title={tab.label}
              aria-label={tab.label}
              class={`flex w-full cursor-pointer items-center justify-center transition ${
                tab.active
                  ? "font-semibold text-blue"
                  : "font-medium text-subtext-0 hover:text-text"
              }`}
            >
              <span class="block max-h-28 truncate text-[0.6875rem] tracking-wider [writing-mode:vertical-rl]">
                {tab.label}
              </span>
            </button>
            <span
              class="pointer-events-none absolute inset-x-0 bottom-0 flex justify-center bg-linear-to-t from-mantle via-mantle to-transparent pt-3 pb-0.5 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 has-[button:focus-visible]:pointer-events-auto has-[button:focus-visible]:opacity-100"
            >
              <button
                type="button"
                onclick={() => tab.close()}
                class="cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-0 hover:text-red"
                title="Close tab"
                aria-label={`Close ${tab.label}`}
              >
                <X class="size-2.5" />
              </button>
            </span>
          </div>
        {/each}
      </div>
    {/if}

    <div class="mt-auto pt-3">
      <button
        type="button"
        onclick={() => ats.toggleInspector()}
        class="cursor-pointer rounded bg-surface-0 p-1.5 text-blue transition hover:bg-surface-1"
        title="Expand inspector"
        aria-label="Expand inspector"
      >
        <PanelRightOpen class="size-3.5" />
      </button>
    </div>
  </aside>
{:else}
  <div
    class="fixed inset-0 z-30 bg-black/50 lg:hidden"
    role="presentation"
    onclick={() => ats.toggleInspector()}
  ></div>
  <aside
    class={`fixed inset-y-0 right-0 z-40 flex h-full flex-col overflow-hidden border-l border-surface-0 bg-mantle shadow-2xl lg:relative lg:z-auto lg:shadow-none ${
      ats.inspectorMaximized ? "inset-x-0 w-full lg:inset-x-auto lg:flex-1" : "w-full max-w-md shrink-0 lg:w-(--inspector-width) lg:max-w-none"
    } ${isResizing ? "select-none" : ""}`}
    style:--inspector-width={ats.inspectorMaximized ? undefined : `${inspectorWidth}px`}
  >
    {#if !ats.inspectorMaximized}
      <!-- Left-edge resize handle (WAI-ARIA Window Splitter pattern) -->
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize inspector"
        aria-valuemin={MIN_WIDTH}
        aria-valuemax={MAX_WIDTH}
        aria-valuenow={inspectorWidth}
        tabindex="0"
        onpointerdown={startResize}
        onkeydown={handleResizeKeyDown}
        class="absolute inset-y-0 left-0 z-10 hidden w-1.5 cursor-col-resize touch-none transition-colors hover:bg-blue/40 focus-visible:bg-blue/60 focus-visible:outline-none lg:block"
      ></div>
    {/if}

    <!-- Merged Inspector Header & Category Switcher -->
    <div class="flex items-center justify-between gap-2 border-b border-surface-0 bg-mantle px-2.5 py-1.5">
      {#if visibleCategories.length === 0}
        <span class="px-0.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
          Inspector
        </span>
      {:else}
        <div
          role="tablist"
          aria-label="Inspector entity categories"
          tabindex="-1"
          onwheel={handleHorizontalWheel}
          onkeydown={handleTablistKeydown}
          class="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        >
          {#each visibleCategories as cat (cat.id)}
            {@const active = ats.inspectorEntity === cat.id}
            <div
              class={`group inline-flex shrink-0 items-center gap-1.5 rounded-md border px-2 py-0.5 text-xs transition ${
                active
                  ? "border-blue bg-surface-0 font-semibold text-blue"
                  : "border-transparent text-subtext-0 hover:border-surface-0 hover:bg-base hover:text-text"
              }`}
            >
              <button
                type="button"
                role="tab"
                aria-selected={active}
                tabindex={active ? 0 : -1}
                onclick={() => (ats.inspectorEntity = cat.id)}
                class="inline-flex cursor-pointer items-center gap-1.5 whitespace-nowrap"
              >
                {#if cat.id === "talent"}
                  <UserRound class="size-3 shrink-0" />
                {:else if cat.id === "job"}
                  <BriefcaseBusiness class="size-3 shrink-0" />
                {:else if cat.id === "client"}
                  <Building2 class="size-3 shrink-0" />
                {:else}
                  <Calendar class="size-3 shrink-0" />
                {/if}
                <span>{cat.label}</span>
              </button>
              <span class="relative inline-flex h-4 min-w-4 shrink-0 items-center justify-center">
                <button
                  type="button"
                  onclick={() => ats.closeAllTabs(cat.id)}
                  class="peer pointer-events-none absolute inset-0 inline-flex cursor-pointer items-center justify-center rounded-full text-overlay-0 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100 hover:bg-mantle hover:text-red focus-visible:pointer-events-auto focus-visible:opacity-100"
                  title={`Close all ${cat.label} tabs`}
                  aria-label={`Close all ${cat.label} tabs`}
                >
                  <X class="size-3" />
                </button>
                <span
                  class="pointer-events-none rounded-full bg-mantle px-1 text-[0.625rem] leading-4 font-semibold text-subtext-1 transition-opacity group-hover:opacity-0 group-focus-within:opacity-0 peer-focus-visible:opacity-0"
                >
                  {cat.count}
                </span>
              </span>
            </div>
          {/each}
        </div>
      {/if}
      <div class="flex shrink-0 items-center gap-1">
        {#if !ats.inspectorMaximized && inspectorWidth !== DEFAULT_WIDTH}
          <button
            type="button"
            onclick={() => (inspectorWidth = DEFAULT_WIDTH)}
            class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue"
            title="Reset inspector width"
            aria-label="Reset inspector width"
          >
            <RotateCcw class="size-3.5" />
          </button>
        {/if}
        <button
          type="button"
          onclick={() => ats.toggleInspectorMaximized()}
          class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue"
          title={ats.inspectorMaximized ? "Restore inspector size" : "Maximize inspector"}
          aria-label={ats.inspectorMaximized ? "Restore inspector size" : "Maximize inspector"}
        >
          {#if ats.inspectorMaximized}
            <Minimize2 class="size-3.5" />
          {:else}
            <Maximize2 class="size-3.5" />
          {/if}
        </button>
        <button
          type="button"
          onclick={() => ats.toggleInspector()}
          class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue"
          title="Collapse inspector"
          aria-label="Collapse inspector"
        >
          <PanelRightClose class="size-3.5" />
        </button>
      </div>
    </div>

    {#if visibleCategories.length === 0}
      <div class="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
        <div class="flex h-10 w-10 items-center justify-center rounded-full bg-surface-0 text-blue">
          <UserRound class="size-5" />
        </div>
        <h2 class="text-sm font-semibold text-text">Nothing Open in Inspector</h2>
        <p class="text-xs leading-relaxed text-overlay-0">
          Click any candidate, job requisition, or client to open it as a tab here.
        </p>
      </div>
    {:else}
      <!-- Tier 2: Open-Record Tab Strip (only shown when > 1 record open in active category) -->
      {#if activeEntityTabs.length > 1}
        <div
          role="tablist"
          aria-label="Open inspector records"
          tabindex="-1"
          onwheel={handleHorizontalWheel}
          onkeydown={handleTablistKeydown}
          class="flex items-center gap-1 overflow-x-auto border-b border-surface-0 bg-crust/40 px-2 py-1 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        >
          {#each activeEntityTabs as tab (tab.id)}
            <div
              class={`group relative inline-flex max-w-44 shrink-0 items-center rounded border px-2 py-0.5 text-[0.6875rem] transition ${
                tab.active
                  ? `${ats.inspectorEntity === "job" ? "border-green/70" : "border-blue/70"} bg-base font-semibold text-rosewater`
                  : "border-surface-0 bg-mantle text-subtext-0 hover:border-surface-1 hover:text-text"
              }`}
            >
              <button
                type="button"
                role="tab"
                aria-selected={tab.active}
                tabindex={tab.active ? 0 : -1}
                onclick={() => tab.open()}
                class="min-w-0 cursor-pointer truncate text-left"
                title={tab.label}
              >
                {tab.label}
              </button>
              <span
                class={`pointer-events-none absolute inset-y-0 right-0 flex items-center rounded-r bg-linear-to-l pr-0.5 pl-4 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100 ${
                  tab.active ? "from-base via-base to-transparent" : "from-mantle via-mantle to-transparent"
                }`}
              >
                <button
                  type="button"
                  onclick={() => tab.close()}
                  class="cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-0 hover:text-red"
                  title="Close tab"
                  aria-label={`Close ${tab.label}`}
                >
                  <X class="size-3" />
                </button>
              </span>
            </div>
          {/each}
        </div>
      {/if}

      <!-- Active Entity Body -->
      {#if ats.inspectorEntity === "talent"}
        <TalentInspector />
      {:else if ats.inspectorEntity === "job"}
        <JobInspector />
      {:else if ats.inspectorEntity === "client"}
        <ClientInspector />
      {:else}
        <EventInspector />
      {/if}
    {/if}
  </aside>
{/if}
