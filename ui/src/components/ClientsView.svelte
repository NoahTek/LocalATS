<script lang="ts">
  import {
    ArrowRight,
    BriefcaseBusiness,
    Building2,
    Pencil,
    Plus,
    Trash2,
    X,
  } from "@lucide/svelte";
  import type { Client, EmploymentType, Job, JobStatus } from "../lib/api";
  import { employmentLabel, formatSalary, jobStatusBadgeClass } from "../lib/format";
  import { ats } from "../lib/state.svelte";

  interface ClientDraft {
    name: string;
    website: string;
    contactName: string;
    contactEmail: string;
    contactPhone: string;
    fee: string;
    notes: string;
  }

  interface JobDraft {
    clientId: number;
    title: string;
    department: string;
    location: string;
    employmentType: EmploymentType;
    status: JobStatus;
    salaryMin: string;
    salaryMax: string;
    currency: string;
    description: string;
  }

  function emptyClientDraft(): ClientDraft {
    return {
      name: "",
      website: "",
      contactName: "",
      contactEmail: "",
      contactPhone: "",
      fee: "15",
      notes: "",
    };
  }

  function clientToDraft(client: Client): ClientDraft {
    return {
      name: client.name,
      website: client.website ?? "",
      contactName: client.contact_name ?? "",
      contactEmail: client.contact_email ?? "",
      contactPhone: client.contact_phone ?? "",
      fee: client.fee_percentage !== null ? String(client.fee_percentage) : "",
      notes: client.notes ?? "",
    };
  }

  function emptyJobDraft(clientId: number): JobDraft {
    return {
      clientId,
      title: "",
      department: "",
      location: "",
      employmentType: "full_time",
      status: "open",
      salaryMin: "",
      salaryMax: "",
      currency: "INR",
      description: "",
    };
  }

  function jobToDraft(job: Job): JobDraft {
    return {
      clientId: job.client_id,
      title: job.title,
      department: job.department ?? "",
      location: job.location ?? "",
      employmentType: job.employment_type,
      status: job.status,
      salaryMin: job.salary_min !== null ? String(job.salary_min) : "",
      salaryMax: job.salary_max !== null ? String(job.salary_max) : "",
      currency: job.currency || "INR",
      description: job.description ?? "",
    };
  }

  function parseOptionalNumber(raw: string): number | null {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    const parsed = Number(trimmed);
    return Number.isFinite(parsed) ? parsed : null;
  }

  function toClientPayload(draft: ClientDraft) {
    return {
      name: draft.name.trim(),
      website: draft.website.trim() || null,
      contact_name: draft.contactName.trim() || null,
      contact_email: draft.contactEmail.trim() || null,
      contact_phone: draft.contactPhone.trim() || null,
      fee_percentage: parseOptionalNumber(draft.fee),
      notes: draft.notes.trim() || null,
    };
  }

  function toJobPayload(draft: JobDraft) {
    return {
      client_id: draft.clientId,
      title: draft.title.trim(),
      department: draft.department.trim() || null,
      location: draft.location.trim() || null,
      employment_type: draft.employmentType,
      status: draft.status,
      salary_min: parseOptionalNumber(draft.salaryMin),
      salary_max: parseOptionalNumber(draft.salaryMax),
      currency: draft.currency.trim() || "INR",
      description: draft.description.trim() || null,
    };
  }

  // Create forms state
  let showClientForm = $state(false);
  let newClient = $state<ClientDraft>(emptyClientDraft());
  let savingClient = $state(false);

  let showJobForm = $state(false);
  let newJob = $state<JobDraft>(emptyJobDraft(0));
  let savingJob = $state(false);

  // Edit & Delete state
  let editingClientId = $state<number | null>(null);
  let editClient = $state<ClientDraft>(emptyClientDraft());
  let savingClientEdit = $state(false);
  let confirmDeleteClientId = $state<number | null>(null);

  let editingJobId = $state<number | null>(null);
  let editJob = $state<JobDraft>(emptyJobDraft(0));
  let savingJobEdit = $state(false);
  let confirmDeleteJobId = $state<number | null>(null);

  const selectedClient = $derived(
    ats.clients.find((c) => c.id === ats.selectedClientId) ?? null
  );

  function toggleCreateClient() {
    showClientForm = !showClientForm;
    if (showClientForm) {
      editingClientId = null;
      confirmDeleteClientId = null;
    }
  }

  function startEditClient(client: Client) {
    showClientForm = false;
    confirmDeleteClientId = null;
    editingClientId = client.id;
    editClient = clientToDraft(client);
  }

  async function handleCreateClient(e: SubmitEvent) {
    e.preventDefault();
    if (!newClient.name.trim()) return;
    savingClient = true;
    try {
      await ats.createClient(toClientPayload(newClient));
      newClient = emptyClientDraft();
      showClientForm = false;
    } catch (err) {
      ats.showNotice("error", `Could not create client: ${String(err)}`);
    } finally {
      savingClient = false;
    }
  }

  async function handleUpdateClient(e: SubmitEvent) {
    e.preventDefault();
    if (editingClientId === null || !editClient.name.trim()) return;
    savingClientEdit = true;
    try {
      await ats.updateClient(editingClientId, toClientPayload(editClient));
      editingClientId = null;
    } catch {
      // Error notice already shown by store
    } finally {
      savingClientEdit = false;
    }
  }

  function toggleCreateJob() {
    showJobForm = !showJobForm;
    if (showJobForm) {
      editingJobId = null;
      confirmDeleteJobId = null;
      const defaultClientId = ats.selectedClientId ?? ats.clients[0]?.id ?? 0;
      newJob = emptyJobDraft(defaultClientId);
    }
  }

  function startEditJob(job: Job) {
    showJobForm = false;
    confirmDeleteJobId = null;
    editingJobId = job.id;
    editJob = jobToDraft(job);
  }

  async function handleCreateJob(e: SubmitEvent) {
    e.preventDefault();
    const targetClientId = newJob.clientId || ats.selectedClientId || ats.clients[0]?.id;
    if (!targetClientId || !newJob.title.trim()) return;
    savingJob = true;
    try {
      await ats.createJob({
        ...toJobPayload(newJob),
        client_id: targetClientId,
      });
      newJob = emptyJobDraft(ats.selectedClientId ?? ats.clients[0]?.id ?? 0);
      showJobForm = false;
    } catch (err) {
      ats.showNotice("error", `Could not create requisition: ${String(err)}`);
    } finally {
      savingJob = false;
    }
  }

  async function handleUpdateJob(e: SubmitEvent) {
    e.preventDefault();
    if (editingJobId === null || !editJob.title.trim()) return;
    savingJobEdit = true;
    try {
      await ats.updateJob(editingJobId, toJobPayload(editJob));
      editingJobId = null;
    } catch {
      // Error notice already shown by store
    } finally {
      savingJobEdit = false;
    }
  }
</script>

{#snippet clientFormFields(draft: ClientDraft)}
  <input
    required
    bind:value={draft.name}
    placeholder="Client company name *"
    class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
  />
  <div class="grid grid-cols-2 gap-2">
    <input
      bind:value={draft.contactName}
      placeholder="Contact name"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    <input
      bind:value={draft.fee}
      type="number"
      step="0.5"
      placeholder="Fee %"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
  </div>
  <div class="grid grid-cols-2 gap-2">
    <input
      bind:value={draft.contactEmail}
      placeholder="Contact email"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    <input
      bind:value={draft.contactPhone}
      placeholder="Phone"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
  </div>
  <input
    bind:value={draft.website}
    placeholder="Website URL"
    class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
  />
  <textarea
    rows="2"
    bind:value={draft.notes}
    placeholder="Account notes..."
    class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
  ></textarea>
{/snippet}

{#snippet jobFormFields(draft: JobDraft)}
  <div class="grid grid-cols-1 gap-2 sm:grid-cols-4">
    <select
      aria-label="Client"
      bind:value={draft.clientId}
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text focus:border-blue focus:outline-none"
    >
      {#each ats.clients as client (client.id)}
        <option value={client.id}>{client.name}</option>
      {/each}
    </select>
    <input
      required
      bind:value={draft.title}
      placeholder="Job title *"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none sm:col-span-2"
    />
    <div class="grid grid-cols-2 gap-2">
      <select
        aria-label="Employment type"
        bind:value={draft.employmentType}
        class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
      >
        <option value="full_time">Full-time</option>
        <option value="contract">Contract</option>
        <option value="part_time">Part-time</option>
        <option value="internship">Internship</option>
      </select>
      <select
        aria-label="Status"
        bind:value={draft.status}
        class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
      >
        <option value="open">Open</option>
        <option value="draft">Draft</option>
        <option value="closed">Closed</option>
      </select>
    </div>
  </div>
  <div class="grid grid-cols-2 gap-2 sm:grid-cols-4">
    <input
      bind:value={draft.department}
      placeholder="Department"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    <input
      bind:value={draft.location}
      placeholder="Location"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    <input
      bind:value={draft.salaryMin}
      type="number"
      placeholder="Min salary"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    <input
      bind:value={draft.salaryMax}
      type="number"
      placeholder="Max salary"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
  </div>
  <div class="flex gap-2">
    <input
      bind:value={draft.currency}
      placeholder="Currency"
      class="w-24 rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      bind:value={draft.description}
      placeholder="Short role summary / description..."
      class="flex-1 rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
  </div>
{/snippet}

<div class="grid h-full flex-1 grid-cols-1 gap-4 overflow-hidden p-5 lg:grid-cols-[340px_1fr]">
  <!-- Clients Column -->
  <section class="flex flex-col overflow-hidden rounded-lg border border-surface-0 bg-mantle">
    <div class="flex items-center justify-between border-b border-surface-0 bg-base px-4 py-3">
      <div>
        <h2 class="inline-flex items-center gap-1.5 text-sm font-bold text-text">
          <Building2 class="size-4 text-blue" />
          <span>Clients ({ats.clients.length})</span>
        </h2>
        <p class="text-[11px] text-overlay-0">Agency client accounts</p>
      </div>
      <button
        type="button"
        onclick={toggleCreateClient}
        class="inline-flex cursor-pointer items-center gap-1 rounded-md bg-blue px-2.5 py-1 text-xs font-semibold text-on-accent hover:brightness-110"
      >
        {#if !showClientForm}
          <Plus class="size-3.5" />
        {/if}
        <span>{showClientForm ? "Cancel" : "Client"}</span>
      </button>
    </div>

    {#if showClientForm}
      <form
        onsubmit={handleCreateClient}
        class="flex flex-col gap-2 border-b border-surface-0 bg-base/70 p-3 text-xs"
      >
        {@render clientFormFields(newClient)}
        <button
          type="submit"
          disabled={savingClient}
          class="cursor-pointer rounded bg-green py-1.5 font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
        >
          {savingClient ? "Saving..." : "Save Client"}
        </button>
      </form>
    {/if}

    <div class="flex-1 overflow-y-auto p-2">
      <button
        type="button"
        onclick={() => {
          confirmDeleteClientId = null;
          void ats.selectClient(null);
        }}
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
        {#if editingClientId === client.id}
          <form
            onsubmit={handleUpdateClient}
            class="mb-1.5 flex flex-col gap-2 rounded-md border border-blue/60 bg-base p-3 text-xs"
          >
            <div class="flex items-center justify-between">
              <span class="text-[11px] font-semibold tracking-wider text-blue uppercase">
                Edit Client
              </span>
              <button
                type="button"
                onclick={() => (editingClientId = null)}
                class="cursor-pointer rounded p-0.5 text-overlay-0 hover:text-text"
                aria-label="Cancel editing client"
              >
                <X class="size-3.5" />
              </button>
            </div>
            {@render clientFormFields(editClient)}
            <div class="flex justify-end gap-1.5 pt-0.5">
              <button
                type="button"
                onclick={() => (editingClientId = null)}
                class="cursor-pointer rounded border border-surface-1 bg-mantle px-2.5 py-1 text-subtext-1 hover:bg-surface-0"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={savingClientEdit}
                class="cursor-pointer rounded bg-green px-3 py-1 font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
              >
                {savingClientEdit ? "Saving..." : "Save"}
              </button>
            </div>
          </form>
        {:else}
          <div
            role="button"
            tabindex="0"
            onclick={() => {
              confirmDeleteClientId = null;
              void ats.selectClient(client.id);
              void ats.openClientTab(client.id, { focus: true });
            }}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                confirmDeleteClientId = null;
                void ats.selectClient(client.id);
                void ats.openClientTab(client.id, { focus: true });
              }
            }}
            class={`mb-1.5 flex w-full cursor-pointer flex-col gap-1 rounded-md border p-3 text-left transition ${
              active
                ? "border-blue bg-blue/10"
                : "border-surface-0 bg-base hover:border-surface-1"
            }`}
          >
            <div class="flex items-center justify-between gap-2">
              <span class="min-w-0 truncate text-sm font-semibold text-text">{client.name}</span>
              <div class="flex shrink-0 items-center gap-1">
                {#if client.fee_percentage !== null}
                  <span class="rounded bg-surface-1 px-1.5 py-0.5 text-[10px] font-semibold text-green">
                    {client.fee_percentage}% fee
                  </span>
                {/if}
                {#if confirmDeleteClientId === client.id}
                  <button
                    type="button"
                    onclick={(e) => {
                      e.stopPropagation();
                      confirmDeleteClientId = null;
                      void ats.deleteClient(client.id);
                    }}
                    class="cursor-pointer rounded bg-red px-1.5 py-0.5 text-[10px] font-bold text-on-accent hover:brightness-110"
                    title="Confirm deleting client and all its requisitions"
                  >
                    Confirm
                  </button>
                  <button
                    type="button"
                    onclick={(e) => {
                      e.stopPropagation();
                      confirmDeleteClientId = null;
                    }}
                    class="cursor-pointer rounded border border-surface-1 bg-mantle p-0.5 text-overlay-0 hover:text-text"
                    title="Cancel delete"
                    aria-label="Cancel delete client"
                  >
                    <X class="size-3" />
                  </button>
                {:else}
                  <button
                    type="button"
                    onclick={(e) => {
                      e.stopPropagation();
                      startEditClient(client);
                    }}
                    class="cursor-pointer rounded border border-surface-1 bg-mantle p-1 text-subtext-0 transition hover:border-blue/60 hover:text-blue"
                    title="Edit client"
                    aria-label="Edit client"
                  >
                    <Pencil class="size-3" />
                  </button>
                  <button
                    type="button"
                    onclick={(e) => {
                      e.stopPropagation();
                      editingClientId = null;
                      confirmDeleteClientId = client.id;
                    }}
                    class="cursor-pointer rounded border border-surface-1 bg-mantle p-1 text-red transition hover:border-red/60 hover:bg-red/10"
                    title="Delete client"
                    aria-label="Delete client"
                  >
                    <Trash2 class="size-3" />
                  </button>
                {/if}
              </div>
            </div>
            {#if confirmDeleteClientId === client.id}
              <p class="text-[11px] font-medium text-red">
                Delete client and all its requisitions?
              </p>
            {/if}
            {#if client.contact_name || client.contact_email || client.contact_phone}
              <div class="truncate text-xs text-subtext-0">
                {[client.contact_name, client.contact_email, client.contact_phone]
                  .filter(Boolean)
                  .join(" • ")}
              </div>
            {/if}
            {#if client.notes}
              <p class="line-clamp-2 text-[11px] text-overlay-0">{client.notes}</p>
            {/if}
          </div>
        {/if}
      {/each}
    </div>
  </section>

  <!-- Job Requisitions Column -->
  <section class="flex flex-col overflow-hidden rounded-lg border border-surface-0 bg-mantle">
    <div class="flex items-center justify-between border-b border-surface-0 bg-base px-4 py-3">
      <div>
        <h2 class="inline-flex items-center gap-1.5 text-sm font-bold text-text">
          <BriefcaseBusiness class="size-4 text-green" />
          <span>
            {selectedClient ? `${selectedClient.name} — Requisitions` : "All Requisitions"} ({ats.jobs.length})
          </span>
        </h2>
        <p class="text-[11px] text-overlay-0">
          Each requisition auto-provisions default Kanban stages (Applied → Hired)
        </p>
      </div>
      <button
        type="button"
        disabled={ats.clients.length === 0}
        onclick={toggleCreateJob}
        class="inline-flex cursor-pointer items-center gap-1 rounded-md bg-green px-3 py-1 text-xs font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
      >
        {#if !showJobForm}
          <Plus class="size-3.5" />
        {/if}
        <span>{showJobForm ? "Cancel" : "New Requisition"}</span>
      </button>
    </div>

    {#if showJobForm}
      <form
        onsubmit={handleCreateJob}
        class="flex flex-col gap-2.5 border-b border-surface-0 bg-base/70 p-4 text-xs"
      >
        {@render jobFormFields(newJob)}
        <div class="flex justify-end">
          <button
            type="submit"
            disabled={savingJob}
            class="cursor-pointer rounded bg-green px-4 py-1.5 font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
          >
            {savingJob ? "Creating..." : "Create Job"}
          </button>
        </div>
      </form>
    {/if}

    <div class="flex-1 space-y-2.5 overflow-y-auto p-4">
      {#if ats.jobs.length === 0}
        <div class="rounded-lg border border-dashed border-surface-0 p-8 text-center text-xs text-overlay-0">
          No requisitions found for this selection. Click "+ New Requisition" to create one.
        </div>
      {:else}
        {#each ats.jobs as job (job.id)}
          {@const client = ats.clients.find((c) => c.id === job.client_id)}
          {#if editingJobId === job.id}
            <form
              onsubmit={handleUpdateJob}
              class="flex flex-col gap-2.5 rounded-lg border border-blue/60 bg-base p-4 text-xs"
            >
              <div class="flex items-center justify-between">
                <span class="text-[11px] font-semibold tracking-wider text-blue uppercase">
                  Edit Requisition
                </span>
                <button
                  type="button"
                  onclick={() => (editingJobId = null)}
                  class="cursor-pointer rounded p-0.5 text-overlay-0 hover:text-text"
                  aria-label="Cancel editing requisition"
                >
                  <X class="size-3.5" />
                </button>
              </div>
              {@render jobFormFields(editJob)}
              <div class="flex justify-end gap-2 pt-0.5">
                <button
                  type="button"
                  onclick={() => (editingJobId = null)}
                  class="cursor-pointer rounded border border-surface-1 bg-mantle px-3 py-1.5 font-medium text-subtext-1 hover:bg-surface-0"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={savingJobEdit}
                  class="cursor-pointer rounded bg-green px-4 py-1.5 font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
                >
                  {savingJobEdit ? "Saving..." : "Save Changes"}
                </button>
              </div>
            </form>
          {:else}
            {@const jobActive = ats.inspectorEntity === "job" && ats.inspectedJobId === job.id}
            <div
              role="button"
              tabindex="0"
              onclick={() => void ats.openJobTab(job.id, { focus: true })}
              onkeydown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  void ats.openJobTab(job.id, { focus: true });
                }
              }}
              class={`flex cursor-pointer flex-wrap items-center justify-between gap-3 rounded-lg border p-4 transition ${
                jobActive
                  ? "border-blue bg-blue/10"
                  : "border-surface-0 bg-base hover:border-surface-1"
              }`}
            >
              <div class="min-w-0 flex-1">
                <div class="flex flex-wrap items-center gap-2">
                  <h3 class="text-sm font-bold text-rosewater">{job.title}</h3>
                  <span
                    class={`rounded px-2 py-0.5 text-[10px] font-semibold uppercase ${jobStatusBadgeClass(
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
                </div>
                {#if job.description}
                  <p class="mt-1.5 text-xs text-overlay-0">{job.description}</p>
                {/if}
              </div>

              <div class="flex shrink-0 items-center gap-1.5">
                <button
                  type="button"
                  onclick={(e) => {
                    e.stopPropagation();
                    startEditJob(job);
                  }}
                  class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs font-medium text-subtext-1 transition hover:border-blue hover:text-blue"
                  title="Edit requisition"
                  aria-label="Edit requisition"
                >
                  <Pencil class="size-3.5" />
                  <span>Edit</span>
                </button>

                {#if confirmDeleteJobId === job.id}
                  <button
                    type="button"
                    onclick={(e) => {
                      e.stopPropagation();
                      confirmDeleteJobId = null;
                      void ats.deleteJob(job.id);
                    }}
                    class="cursor-pointer rounded-md bg-red px-2.5 py-1.5 text-xs font-bold text-on-accent hover:brightness-110"
                    title="Confirm deleting requisition and its pipeline applications"
                  >
                    Confirm?
                  </button>
                  <button
                    type="button"
                    onclick={(e) => {
                      e.stopPropagation();
                      confirmDeleteJobId = null;
                    }}
                    class="cursor-pointer rounded-md border border-surface-1 bg-mantle p-1.5 text-overlay-0 hover:text-text"
                    title="Cancel delete"
                    aria-label="Cancel delete requisition"
                  >
                    <X class="size-3.5" />
                  </button>
                {:else}
                  <button
                    type="button"
                    onclick={(e) => {
                      e.stopPropagation();
                      editingJobId = null;
                      confirmDeleteJobId = job.id;
                    }}
                    class="cursor-pointer rounded-md border border-surface-1 bg-mantle p-1.5 text-red transition hover:border-red/60 hover:bg-red/10"
                    title="Delete requisition"
                    aria-label="Delete requisition"
                  >
                    <Trash2 class="size-3.5" />
                  </button>
                {/if}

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
          {/if}
        {/each}
      {/if}
    </div>
  </section>
</div>
