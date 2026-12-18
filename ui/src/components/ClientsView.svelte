<script lang="ts">
  import {
    ArrowRight,
    BriefcaseBusiness,
    Building2,
    ChevronDown,
    ChevronUp,
    Plus,
  } from "@lucide/svelte";
  import { api, type Client, type Job } from "../lib/api";
  import { employmentLabel, formatSalary, jobStatusBadgeClass } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import ContextMenu from "./ContextMenu.svelte";

  let contextMenu = $state<{
    x: number;
    y: number;
    kind: "client" | "job";
    id: number;
  } | null>(null);
  let showArchived = $state(false);
  let archivedClients = $state<Client[]>([]);
  let loadingArchived = $state(false);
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

  async function toggleArchived() {
    showArchived = !showArchived;
    if (showArchived) {
      loadingArchived = true;
      try {
        archivedClients = await api.listArchivedClients();
      } catch (err) {
        ats.showNotice("error", `Could not load archived clients: ${String(err)}`);
      } finally {
        loadingArchived = false;
      }
    }
  }

  async function handleUnarchive(client: Client) {
    try {
      await api.updateClient(client.id, {
        name: client.name,
        website: client.website,
        contact_name: client.contact_name,
        contact_email: client.contact_email,
        contact_phone: client.contact_phone,
        fee_percentage: client.fee_percentage,
        notes: client.notes,
        status: "active",
      });
      archivedClients = archivedClients.filter((c) => c.id !== client.id);
      await ats.refreshClients();
    } catch (err) {
      ats.showNotice("error", `Could not unarchive client: ${String(err)}`);
    }
  }
  const selectedClient = $derived(
    ats.clients.find((c) => c.id === ats.selectedClientId) ?? null
  );

  function toggleCreateClient() {
    ats.openClientModal();
  }

  function toggleCreateJob() {
    const defaultClientId = ats.selectedClientId ?? ats.clients[0]?.id;
    ats.openJobModal({ defaultClientId });
  }
</script>

<div class="@container flex h-full flex-1 overflow-hidden">
  <div
    class={`flex h-full w-full flex-col gap-4 overflow-hidden p-5 ${
      ats.clientsPanelCollapsed ? "" : "@3xl:flex-row"
    }`}
  >
  <!-- Clients Column -->
  <section
    class={`flex shrink-0 flex-col overflow-hidden rounded-lg border border-surface-0 bg-mantle ${
      ats.clientsPanelCollapsed
        ? ""
        : "max-h-[45%] @3xl:max-h-none @3xl:w-[310px] @5xl:w-[340px]"
    }`}
  >
    <div
      class={`flex items-center justify-between gap-2 bg-base px-4 ${
        ats.clientsPanelCollapsed ? "py-2.5" : "border-b border-surface-0 py-3"
      }`}
    >
      <div class="min-w-0">
        <h2 class="inline-flex max-w-full items-center gap-1.5 text-sm font-bold text-text">
          <Building2 class="size-4 shrink-0 text-blue" />
          <span class="truncate">Clients ({ats.clients.length})</span>
          {#if ats.clientsPanelCollapsed && selectedClient}
            <span class="truncate text-xs font-normal text-subtext-0">• {selectedClient.name}</span>
          {/if}
        </h2>
        {#if !ats.clientsPanelCollapsed}
          <p class="text-[0.6875rem] text-overlay-0">Agency client accounts</p>
        {/if}
      </div>
      <div class="flex shrink-0 items-center gap-1.5">
        {#if !ats.clientsPanelCollapsed}
          <button
            type="button"
            onclick={toggleArchived}
            class={`cursor-pointer rounded-md border px-2 py-1 text-[0.6875rem] font-medium transition ${
              showArchived
                ? "border-yellow/60 bg-yellow/10 text-yellow"
                : "border-surface-1 bg-transparent text-subtext-0 hover:bg-surface-0 hover:text-text"
            }`}
          >
            {showArchived ? "Active" : "Archived"}
          </button>
        {/if}
        <button
          type="button"
          onclick={toggleCreateClient}
          class="inline-flex cursor-pointer items-center gap-1 rounded-md bg-blue px-2.5 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110"
          title="New client"
          aria-label="New client"
        >
          <Plus class="size-3.5" />
          <span>Client</span>
        </button>
        <button
          type="button"
          onclick={() => ats.toggleClientsPanel()}
          class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
          title={ats.clientsPanelCollapsed ? "Expand clients" : "Collapse clients"}
          aria-label={ats.clientsPanelCollapsed ? "Expand clients" : "Collapse clients"}
        >
          {#if ats.clientsPanelCollapsed}
            <ChevronDown class="size-4" />
          {:else}
            <ChevronUp class="size-4" />
          {/if}
        </button>
      </div>
    </div>

    {#if !ats.clientsPanelCollapsed}
      <div class="flex min-h-0 flex-1 flex-col overflow-hidden">

    {#if showArchived}
      <div class="flex-1 space-y-2 overflow-y-auto p-3">
        {#if loadingArchived}
          <p class="p-4 text-center text-xs text-overlay-0">Loading archived clients...</p>
        {:else if archivedClients.length === 0}
          <div class="rounded-lg border border-dashed border-surface-0 p-6 text-center text-xs text-overlay-0">
            No archived clients.
          </div>
        {:else}
          {#each archivedClients as client (client.id)}
            <div class="flex items-center justify-between gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-xs">
              <div class="min-w-0">
                <div class="truncate font-semibold text-text">{client.name}</div>
                {#if client.contact_name}
                  <div class="truncate text-[0.6875rem] text-overlay-0">{client.contact_name}</div>
                {/if}
              </div>
              <button
                type="button"
                onclick={() => handleUnarchive(client)}
                class="shrink-0 cursor-pointer rounded border border-surface-1 px-2 py-1 text-[0.6875rem] font-medium text-subtext-1 hover:border-green hover:text-green"
              >
                Unarchive
              </button>
            </div>
          {/each}
        {/if}
      </div>
    {/if}

    <div class="flex-1 overflow-y-auto p-2">
      <button
        type="button"
        onclick={() => void ats.selectClient(null)}
        class={`mb-1.5 flex w-full cursor-pointer items-center justify-between rounded-md border px-3 py-2 text-left text-xs transition ${
          ats.selectedClientId === null
            ? "border-blue bg-surface-0 font-semibold text-blue"
            : "border-surface-0 bg-base text-subtext-0 hover:border-surface-1"
        }`}
      >
        <span>All Clients</span>
      </button>

      {#each ats.clients as client (client.id)}
        {@const active = ats.selectedClientId === client.id}
        <button
          type="button"
          onclick={() => void ats.selectClient(client.id)}
          ondblclick={() => void ats.openClientTab(client.id, { focus: true })}
          onkeydown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              void ats.selectClient(client.id);
              void ats.openClientTab(client.id, { focus: true });
            }
          }}
          oncontextmenu={(e) => {
            e.preventDefault();
            contextMenu = { x: e.clientX, y: e.clientY, kind: "client", id: client.id };
          }}
          class={`mb-1.5 flex w-full cursor-pointer flex-col gap-1 rounded-md border p-3 text-left transition ${
            active
              ? "border-blue bg-blue/10"
              : "border-surface-0 bg-base hover:border-surface-1"
          }`}
        >
          <div class="flex items-center justify-between gap-2">
            <span class="min-w-0 truncate text-sm font-semibold text-text">{client.name}</span>
          </div>
          {#if client.contact_name || client.contact_email || client.contact_phone}
            <div class="truncate text-xs text-subtext-0">
              {[client.contact_name, client.contact_email, client.contact_phone]
                .filter(Boolean)
                .join(" • ")}
            </div>
          {/if}
          {#if client.notes}
            <p class="line-clamp-2 text-[0.6875rem] text-overlay-0">{client.notes}</p>
          {/if}
        </button>
      {/each}
    </div>
      </div>
    {/if}
  </section>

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
              contextMenu = { x: e.clientX, y: e.clientY, kind: "job", id: job.id };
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
  </div>
</div>

{#if contextMenu}
  {@const menu = contextMenu}
  {@const targetJob = menu.kind === "job" ? ats.jobs.find((j) => j.id === menu.id) : undefined}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    items={menu.kind === "client"
      ? [
          {
            label: "Edit Client",
            icon: "edit",
            onClick: () => {
              const targetClient = ats.clients.find((c) => c.id === menu.id);
              if (targetClient) ats.openClientModal(targetClient);
            },
          },
          {
            label: "Add Note",
            icon: "note",
            onClick: () => {
              void ats.openClientTab(menu.id, { focus: true, expand: true, focusNote: true });
            },
          },
          {
            label: "Archive Client",
            icon: "archive",
            onClick: () => {
              void ats.archiveClient(menu.id);
            },
          },
          {
            label: "Delete Client",
            icon: "delete",
            danger: true,
            onClick: () => {
              void ats.deleteClient(menu.id);
            },
          },
        ]
      : [
          {
            label: "Edit Job",
            icon: "edit",
            onClick: () => {
              if (targetJob) ats.openJobModal({ job: targetJob });
            },
          },
          {
            label: "Edit Pipeline",
            icon: "pipeline",
            onClick: () => {
              if (targetJob) {
                ats.pendingEditPipelineJobId = targetJob.id;
                void ats.jumpToBoard(targetJob.client_id, targetJob.id);
              }
            },
          },
          {
            label: "Add Note",
            icon: "note",
            onClick: () => {
              void ats.openJobTab(menu.id, { focus: true, expand: true, focusNote: true });
            },
          },
          {
            label: "Archive Job",
            icon: "archive",
            onClick: () => {
              void ats.archiveJob(menu.id);
            },
          },
          {
            label: "Delete Job",
            icon: "delete",
            danger: true,
            onClick: () => {
              void ats.deleteJob(menu.id);
            },
          },
        ]}
    onClose={() => (contextMenu = null)}
  />
{/if}
