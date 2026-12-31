<script lang="ts">
  import {
    BriefcaseBusiness,
    Building2,
    Calendar,
    CornerDownLeft,
    HardDrive,
    Kanban,
    LayoutDashboard,
    Settings,
    UserRound,
    Users,
  } from "@lucide/svelte";
  import type { CandidateProfile, Client, Job } from "../../lib/api";
  import { LISTBOX_ID, optionId, type CommandItem, type NavItem } from "./matching";

  let {
    listEl = $bindable<HTMLDivElement | null>(null),
    candidateResults,
    matchedJobs,
    matchedClients,
    matchedNav,
    flatItems,
    activeIndex,
    loadingCandidates,
    onSelectItem,
    onActiveIndexChange,
  }: {
    listEl?: HTMLDivElement | null;
    candidateResults: CandidateProfile[];
    matchedJobs: Job[];
    matchedClients: Client[];
    matchedNav: NavItem[];
    flatItems: CommandItem[];
    activeIndex: number;
    loadingCandidates: boolean;
    onSelectItem: (item: CommandItem) => void;
    onActiveIndexChange: (index: number) => void;
  } = $props();
</script>

<div
  bind:this={listEl}
  id={LISTBOX_ID}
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
          onclick={() => onSelectItem(item)}
          onmouseenter={() => onActiveIndexChange(globalIdx)}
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
          onclick={() => onSelectItem(item)}
          onmouseenter={() => onActiveIndexChange(globalIdx)}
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
          onclick={() => onSelectItem(item)}
          onmouseenter={() => onActiveIndexChange(globalIdx)}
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
          onclick={() => onSelectItem(item)}
          onmouseenter={() => onActiveIndexChange(globalIdx)}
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
