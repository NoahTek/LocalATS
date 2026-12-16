<script lang="ts">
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

  let inspectorWidth = $state(DEFAULT_WIDTH);
  let isResizing = $state(false);

  function startResize(e: PointerEvent) {
    e.preventDefault();
    isResizing = true;
    const startX = e.clientX;
    const startWidth = inspectorWidth;

    const onMove = (moveEvent: PointerEvent) => {
      const delta = startX - moveEvent.clientX;
      inspectorWidth = Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, startWidth + delta));
    };

    const onUp = () => {
      isResizing = false;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  }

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

  function candidateTabLabel(id: number): string {
    const cached = ats.candidateDetailsCache[id]?.profile;
    if (cached) return `${cached.first_name} ${cached.last_name}`.trim();
    const pool = ats.talentPool.find((c) => c.id === id);
    if (pool) return `${pool.first_name} ${pool.last_name}`.trim();
    const card = ats.boardCards.find((c) => c.candidate_profile_id === id);
    return card?.full_name ?? `Candidate #${id}`;
  }

  function jobTabLabel(id: number): string {
    return (
      ats.allJobsCache[id]?.title ??
      ats.jobs.find((j) => j.id === id)?.title ??
      `Job #${id}`
    );
  }

  function clientTabLabel(id: number): string {
    return ats.clients.find((c) => c.id === id)?.name ?? `Client #${id}`;
  }

  function eventTabLabel(id: number): string {
    return ats.eventCache[id]?.title ?? `Event #${id}`;
  }

  function handleHorizontalWheel(e: WheelEvent) {
    if (e.deltaY !== 0 && e.deltaX === 0) {
      e.preventDefault();
      (e.currentTarget as HTMLElement).scrollLeft += e.deltaY;
    }
  }

  const collapsedTabs = $derived.by(() => {
    if (ats.inspectorEntity === "talent") {
      return ats.openTalentIds.map((id) => ({
        id,
        label: candidateTabLabel(id),
        active: ats.selectedCandidateId === id,
        open: () => void ats.openCandidateTab(id, { focus: true }),
      }));
    }
    if (ats.inspectorEntity === "job") {
      return ats.openJobIds.map((id) => ({
        id,
        label: jobTabLabel(id),
        active: ats.inspectedJobId === id,
        open: () => void ats.openJobTab(id, { focus: true }),
      }));
    }
    if (ats.inspectorEntity === "client") {
      return ats.openClientIds.map((id) => ({
        id,
        label: clientTabLabel(id),
        active: ats.inspectedClientId === id,
        open: () => void ats.openClientTab(id, { focus: true }),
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
      }));
    }
    return [];
  });
</script>

{#if ats.inspectorCollapsed}
  <aside class="hidden h-full w-9 shrink-0 flex-col items-center border-l border-surface-0 bg-mantle py-3 sm:flex">
    <button
      type="button"
      onclick={() => ats.toggleInspector()}
      class="cursor-pointer rounded bg-surface-0 p-1.5 text-blue hover:bg-surface-1"
      title="Expand inspector"
      aria-label="Expand inspector"
    >
      <PanelRightOpen class="size-3.5" />
    </button>

    {#if visibleCategories.length > 0}
      <div class="mt-3 flex flex-col items-center gap-1.5">
        {#each visibleCategories as cat (cat.id)}
          {@const active = ats.inspectorEntity === cat.id}
          <button
            type="button"
            onclick={() => {
              ats.inspectorEntity = cat.id;
            }}
            class={`flex cursor-pointer flex-col items-center gap-0.5 rounded border px-1 py-1 text-[0.625rem] font-semibold transition ${
              active
                ? "border-blue bg-surface-0 text-blue"
                : "border-transparent text-subtext-0 hover:border-surface-1 hover:bg-base hover:text-text"
            }`}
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
            <span class="leading-none">{cat.count}</span>
          </button>
        {/each}
      </div>
    {/if}

    {#if ats.showCollapsedInspectorTabs && collapsedTabs.length > 0}
      <div class="my-2.5 h-px w-5 shrink-0 bg-surface-0"></div>
      <div class="flex min-h-0 w-full flex-1 flex-col items-center gap-2 overflow-y-auto py-0.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        {#each collapsedTabs as tab (tab.id)}
          <button
            type="button"
            onclick={() => tab.open()}
            title={tab.label}
            class={`flex w-full shrink-0 cursor-pointer items-center justify-center rounded py-1 transition ${
              tab.active
                ? "font-semibold text-blue"
                : "font-medium text-subtext-0 hover:text-text"
            }`}
          >
            <span class="block max-h-28 truncate text-[0.6875rem] tracking-wider [writing-mode:vertical-rl]">
              {tab.label}
            </span>
          </button>
        {/each}
      </div>
    {/if}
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
      <!-- Left-edge resize handle -->
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize inspector"
        onpointerdown={startResize}
        class="absolute inset-y-0 left-0 z-10 hidden w-1.5 cursor-col-resize transition-colors hover:bg-blue/40 lg:block"
      ></div>
    {/if}

    <!-- Inspector Bar Header -->
    <div class="flex items-center justify-between border-b border-surface-0 bg-mantle px-3 py-2">
      <span class="text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
        Inspector
      </span>
      <div class="flex items-center gap-1">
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
      <!-- Tier 1: Entity Category Switcher (only categories with >= 1 open tab) -->
      <div class="flex flex-wrap items-center gap-1 border-b border-surface-0 bg-base/50 px-2.5 py-1.5">
        {#each visibleCategories as cat (cat.id)}
          {@const active = ats.inspectorEntity === cat.id}
          <div
            class={`inline-flex items-center gap-1 rounded-md border px-2 py-1 text-xs transition ${
              active
                ? "border-blue bg-surface-0 font-semibold text-blue"
                : "border-transparent text-subtext-0 hover:border-surface-0 hover:bg-base hover:text-text"
            }`}
          >
            <button
              type="button"
              onclick={() => (ats.inspectorEntity = cat.id)}
              class="inline-flex cursor-pointer items-center gap-1.5"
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
              <span>{cat.label}</span>
              <span class="rounded-full bg-mantle px-1.5 text-[0.625rem] font-semibold text-subtext-1">
                {cat.count}
              </span>
            </button>
            <button
              type="button"
              onclick={() => ats.closeAllTabs(cat.id)}
              class="cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-mantle hover:text-red"
              title={`Close all ${cat.label} tabs`}
              aria-label={`Close all ${cat.label} tabs`}
            >
              <X class="size-3" />
            </button>
          </div>
        {/each}
      </div>

      <!-- Tier 2: Open-Record Tab Strip -->
      {#if ats.inspectorEntity === "talent" && ats.openTalentIds.length > 0}
        <div
          onwheel={handleHorizontalWheel}
          class="flex items-center gap-1 overflow-x-auto border-b border-surface-0 bg-crust/40 px-2 py-1.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        >
          {#each ats.openTalentIds as cid (cid)}
            {@const active = ats.selectedCandidateId === cid}
            <div
              class={`inline-flex max-w-44 shrink-0 items-center gap-1 rounded border px-2 py-1 text-[0.6875rem] transition ${
                active
                  ? "border-blue/70 bg-base font-semibold text-rosewater"
                  : "border-surface-0 bg-mantle text-subtext-0 hover:border-surface-1 hover:text-text"
              }`}
            >
              <button
                type="button"
                onclick={() => void ats.openCandidateTab(cid, { focus: true })}
                class="min-w-0 cursor-pointer truncate text-left"
                title={candidateTabLabel(cid)}
              >
                {candidateTabLabel(cid)}
              </button>
              <button
                type="button"
                onclick={() => ats.closeCandidateTab(cid)}
                class="shrink-0 cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-0 hover:text-red"
                title="Close tab"
                aria-label={`Close ${candidateTabLabel(cid)}`}
              >
                <X class="size-3" />
              </button>
            </div>
          {/each}
        </div>
      {:else if ats.inspectorEntity === "job" && ats.openJobIds.length > 0}
        <div
          onwheel={handleHorizontalWheel}
          class="flex items-center gap-1 overflow-x-auto border-b border-surface-0 bg-crust/40 px-2 py-1.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        >
          {#each ats.openJobIds as jid (jid)}
            {@const active = ats.inspectedJobId === jid}
            <div
              class={`inline-flex max-w-44 shrink-0 items-center gap-1 rounded border px-2 py-1 text-[0.6875rem] transition ${
                active
                  ? "border-green/70 bg-base font-semibold text-rosewater"
                  : "border-surface-0 bg-mantle text-subtext-0 hover:border-surface-1 hover:text-text"
              }`}
            >
              <button
                type="button"
                onclick={() => void ats.openJobTab(jid, { focus: true })}
                class="min-w-0 cursor-pointer truncate text-left"
                title={jobTabLabel(jid)}
              >
                {jobTabLabel(jid)}
              </button>
              <button
                type="button"
                onclick={() => ats.closeJobTab(jid)}
                class="shrink-0 cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-0 hover:text-red"
                title="Close tab"
                aria-label={`Close ${jobTabLabel(jid)}`}
              >
                <X class="size-3" />
              </button>
            </div>
          {/each}
        </div>
      {:else if ats.inspectorEntity === "client" && ats.openClientIds.length > 0}
        <div
          onwheel={handleHorizontalWheel}
          class="flex items-center gap-1 overflow-x-auto border-b border-surface-0 bg-crust/40 px-2 py-1.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        >
          {#each ats.openClientIds as clid (clid)}
            {@const active = ats.inspectedClientId === clid}
            <div
              class={`inline-flex max-w-44 shrink-0 items-center gap-1 rounded border px-2 py-1 text-[0.6875rem] transition ${
                active
                  ? "border-blue/70 bg-base font-semibold text-rosewater"
                  : "border-surface-0 bg-mantle text-subtext-0 hover:border-surface-1 hover:text-text"
              }`}
            >
              <button
                type="button"
                onclick={() => void ats.openClientTab(clid, { focus: true })}
                class="min-w-0 cursor-pointer truncate text-left"
                title={clientTabLabel(clid)}
              >
                {clientTabLabel(clid)}
              </button>
              <button
                type="button"
                onclick={() => ats.closeClientTab(clid)}
                class="shrink-0 cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-0 hover:text-red"
                title="Close tab"
                aria-label={`Close ${clientTabLabel(clid)}`}
              >
                <X class="size-3" />
              </button>
            </div>
          {/each}
        </div>
      {:else if ats.inspectorEntity === "event" && ats.openEventIds.length > 0}
        <div
          onwheel={handleHorizontalWheel}
          class="flex items-center gap-1 overflow-x-auto border-b border-surface-0 bg-crust/40 px-2 py-1.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        >
          {#each ats.openEventIds as evid (evid)}
            {@const active = ats.inspectedEventId === evid}
            <div
              class={`inline-flex max-w-44 shrink-0 items-center gap-1 rounded border px-2 py-1 text-[0.6875rem] transition ${
                active
                  ? "border-blue/70 bg-base font-semibold text-rosewater"
                  : "border-surface-0 bg-mantle text-subtext-0 hover:border-surface-1 hover:text-text"
              }`}
            >
              <button
                type="button"
                onclick={() => {
                  const ev = ats.eventCache[evid];
                  if (ev) ats.openEventTab(ev, { focus: true });
                }}
                class="min-w-0 cursor-pointer truncate text-left"
                title={eventTabLabel(evid)}
              >
                {eventTabLabel(evid)}
              </button>
              <button
                type="button"
                onclick={() => ats.closeEventTab(evid)}
                class="shrink-0 cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-0 hover:text-red"
                title="Close tab"
                aria-label={`Close ${eventTabLabel(evid)}`}
              >
                <X class="size-3" />
              </button>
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
