<script lang="ts">
  import { ArrowRight, BriefcaseBusiness, Plus } from "@lucide/svelte";
  import { api, type Client, type Job } from "../../lib/api";
  import { employmentLabel, formatSalary, jobStatusBadgeClass } from "../../lib/format";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    selectedClient: Client | null;
    onJobContextMenu: (e: MouseEvent, jobId: number) => void;
  }

  let { selectedClient, onJobContextMenu }: Props = $props();

  let showArchivedJobs = $state(false);
  let archivedJobs = $state<Job[]>([]);
  let loadingArchivedJobs = $state(false);

  async function loadArchivedJobs() {
    loadingArchivedJobs = true;
    try {
      archivedJobs = await api.listArchivedJobs(ats.selectedClientId);
    } catch (err) {
      ats.showNotice("error", `Could not load archived requisitions: ${String(err)}`);
    } finally {
      loadingArchivedJobs = false;
    }
  }

  async function toggleArchivedJobs() {
    showArchivedJobs = !showArchivedJobs;
    if (showArchivedJobs) {
      await loadArchivedJobs();
    }
  }

  $effect(() => {
    void ats.selectedClientId;
    if (showArchivedJobs) {
      void loadArchivedJobs();
    }
  });

  async function handleUnarchiveJob(job: Job) {
    try {
      await api.updateJob(job.id, {
        client_id: job.client_id,
        title: job.title,
        department: job.department,
        location: job.location,
        employment_type: job.employment_type,
        salary_min: job.salary_min,
        salary_max: job.salary_max,
        currency: job.currency,
        fee_percentage: job.fee_percentage,
        status: "open",
        description: job.description,
      });
      archivedJobs = archivedJobs.filter((j) => j.id !== job.id);
      await ats.refreshJobs();
      ats.showNotice("success", `Unarchived "${job.title}".`);
    } catch (err) {
      ats.showNotice("error", `Could not unarchive requisition: ${String(err)}`);
    }
  }

  function toggleCreateJob() {
    const defaultClientId = ats.selectedClientId ?? ats.clients[0]?.id;
    ats.openJobModal({ defaultClientId });
  }
</script>

<!-- Job Requisitions Column -->
<section class="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-surface-0 bg-mantle">
  <div class="flex flex-wrap items-center justify-between gap-2 border-b border-surface-0 bg-base px-4 py-3">
    <div class="min-w-0 flex-1">
      <h2 class="inline-flex flex-wrap items-center gap-1.5 text-sm font-bold text-text">
        <BriefcaseBusiness class="size-4 text-green" />
        <span>
          {selectedClient ? `${selectedClient.name} — Requisitions` : "All Requisitions"} ({ats.jobs.length})
        </span>
        {#if selectedClient}
          <button
            type="button"
            onclick={() => void ats.selectClient(null)}
            class="ml-1 cursor-pointer rounded border border-surface-1 px-1.5 py-0.5 text-[0.625rem] font-medium text-subtext-0 transition hover:bg-surface-0 hover:text-text"
            title="Show all clients' requisitions"
          >
            Show all
          </button>
        {/if}
      </h2>
      <p class="text-[0.6875rem] text-overlay-0">
        Each requisition auto-provisions default Kanban stages (Applied → Hired)
      </p>
    </div>
    <div class="flex shrink-0 items-center gap-1.5">
      <button
        type="button"
        onclick={toggleArchivedJobs}
        class={`cursor-pointer rounded-md border px-2 py-1 text-[0.6875rem] font-medium transition ${
          showArchivedJobs
            ? "border-yellow/60 bg-yellow/10 text-yellow"
            : "border-surface-1 bg-transparent text-subtext-0 hover:bg-surface-0 hover:text-text"
        }`}
      >
        {showArchivedJobs ? "Active" : "Archived"}
      </button>
      <button
        type="button"
        disabled={ats.clients.length === 0}
        onclick={toggleCreateJob}
        class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md bg-green px-3 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
      >
        <Plus class="size-3.5" />
        <span>New Requisition</span>
      </button>
    </div>
  </div>

  {#if showArchivedJobs}
    <div class="flex-1 space-y-2 overflow-y-auto p-4">
      {#if loadingArchivedJobs}
        <p class="p-4 text-center text-xs text-overlay-0">Loading archived requisitions...</p>
      {:else if archivedJobs.length === 0}
        <div class="rounded-lg border border-dashed border-surface-0 p-8 text-center text-xs text-overlay-0">
          No archived requisitions.
        </div>
      {:else}
        {#each archivedJobs as job (job.id)}
          {@const client = ats.clients.find((c) => c.id === job.client_id)}
          <div class="flex items-center justify-between gap-3 rounded-lg border border-surface-0 bg-base px-4 py-3 text-xs">
            <div class="min-w-0">
              <div class="flex flex-wrap items-center gap-2">
                <span class="truncate text-sm font-bold text-rosewater">{job.title}</span>
                {#if client}
                  <span class="text-xs text-subtext-0">• {client.name}</span>
                {/if}
              </div>
              <div class="mt-0.5 flex flex-wrap items-center gap-2 text-[0.6875rem] text-overlay-0">
                <span>{job.department ?? "General"}</span>
                <span>• {job.location ?? "Remote"}</span>
                <span>• {employmentLabel(job.employment_type)}</span>
              </div>
            </div>
            <button
              type="button"
              onclick={() => handleUnarchiveJob(job)}
              class="shrink-0 cursor-pointer rounded border border-surface-1 px-2.5 py-1 text-[0.6875rem] font-medium text-subtext-1 hover:border-green hover:text-green"
            >
              Unarchive
            </button>
          </div>
        {/each}
      {/if}
    </div>
  {:else}
    <div class="flex-1 space-y-2.5 overflow-y-auto p-4">
      {#if ats.jobs.length === 0}
        <div class="rounded-lg border border-dashed border-surface-0 p-8 text-center text-xs text-overlay-0">
          No requisitions found for this selection. Click "+ New Requisition" to create one.
        </div>
      {:else}
        {#each ats.jobs as job (job.id)}
          {@const client = ats.clients.find((c) => c.id === job.client_id)}
          {@const jobActive = ats.inspectorEntity === "job" && ats.inspectedJobId === job.id}
          <div
            role="group"
            class={`relative flex flex-wrap items-center justify-between gap-3 rounded-lg border p-4 transition ${
              jobActive
                ? "border-blue bg-blue/10"
                : "border-surface-0 bg-base hover:border-surface-1"
            }`}
            oncontextmenu={(e) => {
              e.preventDefault();
              onJobContextMenu(e, job.id);
            }}
          >
            <button
              type="button"
              onclick={() => (ats.inspectedJobId = job.id)}
              ondblclick={() => void ats.openJobTab(job.id, { focus: true })}
              onkeydown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  void ats.openJobTab(job.id, { focus: true });
                }
              }}
              class="min-w-0 flex-1 cursor-pointer text-left outline-none after:absolute after:inset-0"
            >
              <div class="flex flex-wrap items-center gap-2">
                <h3 class="text-sm font-bold text-rosewater">{job.title}</h3>
                <span
                  class={`rounded px-2 py-0.5 text-[0.625rem] font-semibold uppercase ${jobStatusBadgeClass(
                    job.status
                  )}`}
                >
                  {job.status}
                </span>
                {#if client}
                  <span class="text-xs text-subtext-0">• {client.name}</span>
                {/if}
              </div>
              <div class="mt-1 flex flex-wrap items-center gap-3 text-xs text-subtext-0">
                <span>{job.department ?? "General"}</span>
                <span>• {job.location ?? "Remote"}</span>
                <span>• {employmentLabel(job.employment_type)}</span>
                <span class="font-semibold text-green">
                  • {formatSalary(job.salary_min, job.salary_max, job.currency)}
                </span>
                {#if job.fee_percentage !== null && job.fee_percentage !== undefined}
                  <span class="rounded bg-surface-1 px-1.5 py-0.5 text-[0.625rem] font-semibold text-green">
                    {job.fee_percentage}% fee
                  </span>
                {/if}
              </div>
              {#if job.description}
                <p class="mt-1.5 line-clamp-2 text-xs text-overlay-0">{job.description}</p>
              {/if}
            </button>

            <div class="relative z-10 flex shrink-0 items-center gap-1.5">
              <button
                type="button"
                onclick={(e) => {
                  e.stopPropagation();
                  void ats.jumpToBoard(job.client_id, job.id);
                }}
                class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-blue/50 bg-surface-0 px-3 py-1.5 text-xs font-semibold text-blue transition hover:bg-blue hover:text-on-accent"
              >
                <span>Open Board</span>
                <ArrowRight class="size-3.5" />
              </button>
            </div>
          </div>
        {/each}
      {/if}
    </div>
  {/if}
</section>
