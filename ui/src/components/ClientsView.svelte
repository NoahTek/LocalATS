<script lang="ts">
  import { ArrowRight, BriefcaseBusiness, Building2, Plus } from "@lucide/svelte";
  import { api, type Client, type EmploymentType, type JobStatus } from "../lib/api";
  import { employmentLabel, formatSalary, jobStatusBadgeClass } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import ContextMenu from "./ContextMenu.svelte";
  import PipelineStageEditor, { type EditableStage } from "./PipelineStageEditor.svelte";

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
    fee: string;
    saveFeeAsDefault: boolean;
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

  function emptyJobDraft(clientId: number): JobDraft {
    const client = ats.clients.find((c) => c.id === clientId);
    const defaultFee = client?.fee_percentage !== null && client?.fee_percentage !== undefined
      ? String(client.fee_percentage)
      : "";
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
      fee: defaultFee,
      saveFeeAsDefault: false,
      description: "",
    };
  }

  function parseOptionalNumber(raw: string | number | null | undefined): number | null {
    if (raw === null || raw === undefined) return null;
    const trimmed = String(raw).replace(/,/g, "").trim();
    if (!trimmed) return null;
    const parsed = Number(trimmed);
    return Number.isFinite(parsed) ? parsed : null;
  }

  function formatIndianInput(raw: string): string {
    const digits = raw.replace(/[^\d]/g, "");
    if (!digits) return "";
    return Number(digits).toLocaleString("en-IN");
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
      fee_percentage: parseOptionalNumber(draft.fee),
      save_fee_as_client_default: draft.saveFeeAsDefault,
      description: draft.description.trim() || null,
    };
  }

  // Create forms state
  let showClientForm = $state(false);
  let contextMenu = $state<{
    x: number;
    y: number;
    kind: "client" | "job";
    id: number;
  } | null>(null);
  let showArchived = $state(false);
  let archivedClients = $state<Client[]>([]);
  let loadingArchived = $state(false);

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
  let newClient = $state<ClientDraft>(emptyClientDraft());
  let savingClient = $state(false);

  let showJobForm = $state(false);
  let newJob = $state<JobDraft>(emptyJobDraft(0));
  let savingJob = $state(false);

  const selectedClient = $derived(
    ats.clients.find((c) => c.id === ats.selectedClientId) ?? null
  );

  function toggleCreateClient() {
    showClientForm = !showClientForm;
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

  function toggleCreateJob() {
    showJobForm = !showJobForm;
    if (showJobForm) {
      const defaultClientId = ats.selectedClientId ?? ats.clients[0]?.id ?? 0;
      newJob = emptyJobDraft(defaultClientId);
    }
  }

  let customizePipeline = $state(false);
  let customStages = $state<EditableStage[]>([]);
  let saveAsClientDefault = $state(false);

  function initCustomStages(clientId: number) {
    const client = ats.clients.find((c) => c.id === clientId);
    if (client?.default_pipeline_stages && client.default_pipeline_stages.length > 0) {
      customStages = client.default_pipeline_stages.map((s) => ({
        name: s.name,
        stage_type: s.stage_type,
      }));
    } else {
      customStages = [
        { name: "Screening", stage_type: "screening" },
        { name: "Interview", stage_type: "interview" },
        { name: "Shortlisted", stage_type: "shortlisted" },
        { name: "Offer", stage_type: "offer" },
      ];
    }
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
        ...(customizePipeline
          ? {
              pipeline_stages: customStages.map((s) => ({
                name: s.name.trim() || s.stage_type,
                stage_type: s.stage_type,
              })),
              save_as_client_default: saveAsClientDefault,
            }
          : {}),
      });
      newJob = emptyJobDraft(ats.selectedClientId ?? ats.clients[0]?.id ?? 0);
      customizePipeline = false;
      saveAsClientDefault = false;
      showJobForm = false;
    } catch (err) {
      ats.showNotice("error", `Could not create requisition: ${String(err)}`);
    } finally {
      savingJob = false;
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
      bind:value={draft.website}
      placeholder="Website"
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
  <div class="grid grid-cols-1 gap-2 sm:grid-cols-3">
    <input
      type="number"
      step="0.5"
      min="0"
      max="100"
      bind:value={draft.fee}
      placeholder="Fee % (optional)"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    <label class="flex cursor-pointer items-center gap-2 text-xs text-subtext-1 sm:col-span-2">
      <input
        type="checkbox"
        bind:checked={draft.saveFeeAsDefault}
        class="h-3.5 w-3.5 rounded border-surface-1 text-blue focus:ring-blue"
      />
      <span>
        Set as default fee for {ats.clients.find((c) => c.id === draft.clientId)?.name ?? "this company"}
      </span>
    </label>
  </div>
  <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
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
  </div>
  <div class="grid grid-cols-[84px_1fr_1fr] gap-2">
    <input
      bind:value={draft.currency}
      placeholder="Currency"
      aria-label="Currency"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      value={draft.salaryMin}
      oninput={(e) => {
        draft.salaryMin = formatIndianInput(e.currentTarget.value);
      }}
      type="text"
      inputmode="numeric"
      placeholder="Min salary (e.g. 12,00,000)"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    <input
      value={draft.salaryMax}
      oninput={(e) => {
        draft.salaryMax = formatIndianInput(e.currentTarget.value);
      }}
      type="text"
      inputmode="numeric"
      placeholder="Max salary (e.g. 18,00,000)"
      class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
  </div>
  <textarea
    rows="2"
    bind:value={draft.description}
    placeholder="Short role summary / description..."
    class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
  ></textarea>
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
        <p class="text-[0.6875rem] text-overlay-0">Agency client accounts</p>
      </div>
      <div class="flex items-center gap-1.5">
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
        <button
          type="button"
          onclick={toggleCreateClient}
          class={`inline-flex cursor-pointer items-center gap-1 rounded-md px-2.5 py-1 text-xs font-semibold transition ${
            showClientForm
              ? "border border-surface-1 bg-transparent text-subtext-0 hover:bg-surface-0 hover:text-text"
              : "bg-blue text-on-accent hover:brightness-110"
          }`}
        >
          {#if !showClientForm}
            <Plus class="size-3.5" />
          {/if}
          <span>{showClientForm ? "Cancel" : "Client"}</span>
        </button>
      </div>
    </div>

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

    {#if showClientForm}
      <form
        onsubmit={handleCreateClient}
        class="flex flex-col gap-2 border-b border-surface-0 bg-base/70 p-3 text-xs"
      >
        {@render clientFormFields(newClient)}
        <button
          type="submit"
          disabled={savingClient || !newClient.name.trim()}
          class="cursor-pointer rounded bg-green py-1.5 font-semibold text-on-accent hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-50"
        >
          {savingClient ? "Saving..." : "Save Client"}
        </button>
      </form>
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
        <div
          role="button"
          tabindex="0"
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
        </div>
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
        <p class="text-[0.6875rem] text-overlay-0">
          Each requisition auto-provisions default Kanban stages (Applied → Hired)
        </p>
      </div>
      <button
        type="button"
        disabled={ats.clients.length === 0}
        onclick={toggleCreateJob}
        class={`inline-flex cursor-pointer items-center gap-1 rounded-md px-3 py-1 text-xs font-semibold transition disabled:opacity-50 ${
          showJobForm
            ? "border border-surface-1 bg-transparent text-subtext-0 hover:bg-surface-0 hover:text-text"
            : "bg-green text-on-accent hover:brightness-110"
        }`}
      >
        {#if !showJobForm}
          <Plus class="size-3.5" />
        {/if}
        <span>{showJobForm ? "Cancel" : "New Requisition"}</span>
      </button>
    </div>

    {#if showJobForm}
      {@const minSal = parseOptionalNumber(newJob.salaryMin)}
      {@const maxSal = parseOptionalNumber(newJob.salaryMax)}
      {@const salaryRangeInvalid = minSal !== null && maxSal !== null && minSal > maxSal}
      <form
        onsubmit={handleCreateJob}
        class="flex flex-col gap-2.5 border-b border-surface-0 bg-base/70 p-4 text-xs"
      >
        {@render jobFormFields(newJob)}

        <div class="rounded border border-surface-0 bg-mantle/60 p-2.5">
          <label class="flex cursor-pointer items-center justify-between gap-2 text-xs font-medium text-text">
            <span>Customize pipeline stages</span>
            <input
              type="checkbox"
              checked={customizePipeline}
              onchange={(e) => {
                const checked = (e.currentTarget as HTMLInputElement).checked;
                customizePipeline = checked;
                if (checked) {
                  const cid = newJob.clientId || ats.selectedClientId || ats.clients[0]?.id || 0;
                  initCustomStages(cid);
                }
              }}
              class="h-3.5 w-3.5 rounded border-surface-1 text-blue focus:ring-blue"
            />
          </label>
          {#if customizePipeline}
            {@const targetClient = ats.clients.find((c) => c.id === (newJob.clientId || ats.selectedClientId || ats.clients[0]?.id))}
            <div class="mt-2.5">
              <PipelineStageEditor
                bind:stages={customStages}
                bind:saveAsClientDefault={saveAsClientDefault}
                clientName={targetClient?.name ?? null}
              />
            </div>
          {/if}
        </div>
        <div class="flex items-center justify-between gap-2">
          {#if salaryRangeInvalid}
            <span class="text-[0.6875rem] text-red">Min salary cannot exceed Max salary.</span>
          {:else}
            <span></span>
          {/if}
          <button
            type="submit"
            disabled={savingJob || !newJob.title.trim() || salaryRangeInvalid}
            class="cursor-pointer rounded bg-green px-4 py-1.5 font-semibold text-on-accent hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-50"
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
          {@const jobActive = ats.inspectorEntity === "job" && ats.inspectedJobId === job.id}
          <div
            role="button"
            tabindex="0"
            onclick={() => (ats.inspectedJobId = job.id)}
            ondblclick={() => void ats.openJobTab(job.id, { focus: true })}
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
            oncontextmenu={(e) => {
              e.preventDefault();
              contextMenu = { x: e.clientX, y: e.clientY, kind: "job", id: job.id };
            }}
          >
            <div class="min-w-0 flex-1">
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
                <p class="mt-1.5 text-xs text-overlay-0">{job.description}</p>
              {/if}
            </div>

            <div class="flex shrink-0 items-center gap-1.5">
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
  </section>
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
              void ats.openClientTab(menu.id, { focus: true, edit: true });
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
              void ats.openJobTab(menu.id, { focus: true, edit: true });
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
