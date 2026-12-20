<script lang="ts">
  import { BriefcaseBusiness, Building2, Kanban, Users } from "@lucide/svelte";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    openJobsCount: number;
    draftJobsCount: number;
    totalJobsCount: number;
    totalActivePipeline: number;
    totalCandidatesCount: number;
    unsubmittedCount: number;
  }

  let {
    openJobsCount,
    draftJobsCount,
    totalJobsCount,
    totalActivePipeline,
    totalCandidatesCount,
    unsubmittedCount,
  }: Props = $props();
</script>

<section class="grid grid-cols-2 gap-3 lg:grid-cols-4" aria-label="Workspace metrics">
  <button
    type="button"
    onclick={() => (ats.currentTab = "clients")}
    class="group flex cursor-pointer flex-col rounded-lg border border-surface-0 bg-mantle p-3.5 text-left transition hover:border-blue/60 hover:bg-surface-0/40"
  >
    <div class="flex items-center justify-between text-[0.6875rem] font-medium text-subtext-0">
      <span>Open Roles</span>
      <BriefcaseBusiness class="size-3.5 text-blue" />
    </div>
    <div class="mt-1.5 text-2xl font-bold text-text">{openJobsCount}</div>
    <div class="mt-1 text-[0.6875rem] text-overlay-0">
      {draftJobsCount > 0 ? `${draftJobsCount} draft` : `${totalJobsCount} total jobs`}
    </div>
  </button>

  <button
    type="button"
    onclick={() => (ats.currentTab = "pipeline")}
    class="group flex cursor-pointer flex-col rounded-lg border border-surface-0 bg-mantle p-3.5 text-left transition hover:border-blue/60 hover:bg-surface-0/40"
  >
    <div class="flex items-center justify-between text-[0.6875rem] font-medium text-subtext-0">
      <span>Active Pipeline</span>
      <Kanban class="size-3.5 text-yellow" />
    </div>
    <div class="mt-1.5 text-2xl font-bold text-text">{totalActivePipeline}</div>
    <div class="mt-1 text-[0.6875rem] text-overlay-0">
      Across {openJobsCount} open {openJobsCount === 1 ? "role" : "roles"}
    </div>
  </button>

  <button
    type="button"
    onclick={() => (ats.currentTab = "talent_pool")}
    class="group flex cursor-pointer flex-col rounded-lg border border-surface-0 bg-mantle p-3.5 text-left transition hover:border-blue/60 hover:bg-surface-0/40"
  >
    <div class="flex items-center justify-between text-[0.6875rem] font-medium text-subtext-0">
      <span>Talent Pool</span>
      <Users class="size-3.5 text-green" />
    </div>
    <div class="mt-1.5 text-2xl font-bold text-text">{totalCandidatesCount}</div>
    <div class="mt-1 text-[0.6875rem] text-overlay-0">
      {unsubmittedCount} unsubmitted
    </div>
  </button>

  <button
    type="button"
    onclick={() => (ats.currentTab = "clients")}
    class="group flex cursor-pointer flex-col rounded-lg border border-surface-0 bg-mantle p-3.5 text-left transition hover:border-blue/60 hover:bg-surface-0/40"
  >
    <div class="flex items-center justify-between text-[0.6875rem] font-medium text-subtext-0">
      <span>Clients</span>
      <Building2 class="size-3.5 text-mauve" />
    </div>
    <div class="mt-1.5 text-2xl font-bold text-text">{ats.clients.length}</div>
    <div class="mt-1 text-[0.6875rem] text-overlay-0">Active accounts</div>
  </button>
</section>
