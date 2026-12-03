<script lang="ts">
  import {
    BriefcaseBusiness,
    Building2,
    PanelRightClose,
    PanelRightOpen,
    RotateCcw,
    UserRound,
    X,
  } from "@lucide/svelte";
  import { ats, type InspectorEntity } from "../lib/state.svelte";
  import ClientInspector from "./ClientInspector.svelte";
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

  const collapsedLabel = $derived.by(() => {
    if (
      ats.inspectorEntity === "talent" &&
      ats.selectedCandidateId !== null &&
      ats.openTalentIds.includes(ats.selectedCandidateId)
    ) {
      return candidateTabLabel(ats.selectedCandidateId);
    }
    if (
      ats.inspectorEntity === "job" &&
      ats.inspectedJobId !== null &&
      ats.openJobIds.includes(ats.inspectedJobId)
    ) {
      return jobTabLabel(ats.inspectedJobId);
    }
    if (
      ats.inspectorEntity === "client" &&
      ats.inspectedClientId !== null &&
      ats.openClientIds.includes(ats.inspectedClientId)
    ) {
      return clientTabLabel(ats.inspectedClientId);
    }
    return "";
  });
</script>

{#if ats.inspectorCollapsed}
  <aside class="flex h-full w-9 shrink-0 flex-col items-center border-l border-surface-0 bg-mantle py-3">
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
              ats.inspectorCollapsed = false;
            }}
            class={`flex cursor-pointer flex-col items-center gap-0.5 rounded border px-1 py-1 text-[10px] font-semibold transition ${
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
            {:else}
              <Building2 class="size-3" />
            {/if}
            <span class="leading-none">{cat.count}</span>
          </button>
        {/each}
      </div>
    {/if}

    {#if collapsedLabel}
      <div class="my-2.5 h-px w-5 bg-surface-0"></div>
      <span
        class="truncate text-[11px] font-medium tracking-wider text-subtext-0 [writing-mode:vertical-rl]"
      >
        {collapsedLabel}
      </span>
    {/if}
  </aside>
{:else}
  <aside
    class={`relative flex h-full shrink-0 flex-col overflow-hidden border-l border-surface-0 bg-mantle ${
      isResizing ? "select-none" : ""
    }`}
    style:width={`${inspectorWidth}px`}
  >
    <!-- Left-edge resize handle -->
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize inspector"
      onpointerdown={startResize}
      class="absolute inset-y-0 left-0 z-10 w-1.5 cursor-col-resize transition-colors hover:bg-blue/40"
    ></div>

    <!-- Inspector Bar Header -->
    <div class="flex items-center justify-between border-b border-surface-0 bg-mantle px-3 py-2">
      <span class="text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
        Inspector
      </span>
      <div class="flex items-center gap-1">
        {#if inspectorWidth !== DEFAULT_WIDTH}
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
              {:else}
                <Building2 class="size-3" />
              {/if}
              <span>{cat.label}</span>
              <span class="rounded-full bg-mantle px-1.5 text-[10px] font-semibold text-subtext-1">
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
        <div class="flex items-center gap-1 overflow-x-auto border-b border-surface-0 bg-crust/40 px-2 py-1.5">
          {#each ats.openTalentIds as cid (cid)}
            {@const active = ats.selectedCandidateId === cid}
            <div
              class={`inline-flex max-w-44 shrink-0 items-center gap-1 rounded border px-2 py-1 text-[11px] transition ${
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
        <div class="flex items-center gap-1 overflow-x-auto border-b border-surface-0 bg-crust/40 px-2 py-1.5">
          {#each ats.openJobIds as jid (jid)}
            {@const active = ats.inspectedJobId === jid}
            <div
              class={`inline-flex max-w-44 shrink-0 items-center gap-1 rounded border px-2 py-1 text-[11px] transition ${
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
        <div class="flex items-center gap-1 overflow-x-auto border-b border-surface-0 bg-crust/40 px-2 py-1.5">
          {#each ats.openClientIds as clid (clid)}
            {@const active = ats.inspectedClientId === clid}
            <div
              class={`inline-flex max-w-44 shrink-0 items-center gap-1 rounded border px-2 py-1 text-[11px] transition ${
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
      {/if}

      <!-- Active Entity Body -->
      {#if ats.inspectorEntity === "talent"}
        <TalentInspector />
      {:else if ats.inspectorEntity === "job"}
        <JobInspector />
      {:else}
        <ClientInspector />
      {/if}
    {/if}
  </aside>
{/if}
