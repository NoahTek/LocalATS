<script lang="ts">
  import { onDestroy } from "svelte";
  import {
    BriefcaseBusiness,
    Building2,
    Calendar,
    Maximize2,
    Minimize2,
    PanelRightClose,
    RotateCcw,
    UserRound,
    X,
  } from "@lucide/svelte";
  import { ats } from "../lib/state.svelte";
  import ClientInspector from "./ClientInspector.svelte";
  import EventInspector from "./EventInspector.svelte";
  import JobInspector from "./JobInspector.svelte";
  import TalentInspector from "./TalentInspector.svelte";
  import CollapsedInspectorRail from "./inspector/CollapsedInspectorRail.svelte";
  import {
    DEFAULT_WIDTH,
    MAX_WIDTH,
    MIN_WIDTH,
    attachInspectorResize,
    getNextWidthFromKey,
  } from "./inspector/resize";
  import {
    buildActiveEntityTabs,
    buildVisibleCategories,
    handleHorizontalWheel,
    handleTablistKeydown,
  } from "./inspector/tabs";

  let inspectorWidth = $state(DEFAULT_WIDTH);
  let isResizing = $state(false);
  let cleanupResize: (() => void) | null = null;

  function handleResizeKeyDown(e: KeyboardEvent) {
    const nextWidth = getNextWidthFromKey(e.key, e.shiftKey, inspectorWidth);
    if (nextWidth !== null) {
      e.preventDefault();
      inspectorWidth = nextWidth;
    }
  }

  function startResize(e: PointerEvent) {
    if (e.button !== 0 && e.pointerType === "mouse") return;
    cleanupResize?.();
    cleanupResize = attachInspectorResize(e, {
      currentWidth: inspectorWidth,
      onWidthChange: (width) => {
        inspectorWidth = width;
      },
      onResizingChange: (resizing) => {
        isResizing = resizing;
      },
      onCleanupComplete: () => {
        cleanupResize = null;
      },
    });
  }

  onDestroy(() => {
    cleanupResize?.();
  });

  const visibleCategories = $derived(buildVisibleCategories(ats));
  const activeEntityTabs = $derived(buildActiveEntityTabs(ats));
</script>

{#if ats.inspectorCollapsed}
  <CollapsedInspectorRail {visibleCategories} {activeEntityTabs} />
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
