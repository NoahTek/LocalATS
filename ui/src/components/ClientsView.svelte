<script lang="ts">
  import { ArrowRight, BriefcaseBusiness, Building2, Plus } from "@lucide/svelte";
  import type { EmploymentType } from "../lib/api";
  import { ats } from "../lib/state.svelte";

  let showClientForm = $state(false);
  let showJobForm = $state(false);

  // Client form state
  let clientName = $state("");
  let clientWebsite = $state("");
  let clientContactName = $state("");
  let clientContactEmail = $state("");
  let clientContactPhone = $state("");
  let clientFee = $state("15");
  let clientNotes = $state("");
  let savingClient = $state(false);

  // Job form state
  let jobTitle = $state("");
  let jobDepartment = $state("");
  let jobLocation = $state("");
  let jobType = $state<EmploymentType>("full_time");
  let jobSalaryMin = $state("");
  let jobSalaryMax = $state("");
  let jobCurrency = $state("INR");
  let jobDescription = $state("");
  let savingJob = $state(false);

  const selectedClient = $derived(
    ats.clients.find((c) => c.id === ats.selectedClientId) ?? null
  );

  async function handleCreateClient(e: SubmitEvent) {
    e.preventDefault();
    if (!clientName.trim()) return;
    savingClient = true;
    try {
      await ats.createClient({
        name: clientName.trim(),
        website: clientWebsite.trim() || null,
        contact_name: clientContactName.trim() || null,
        contact_email: clientContactEmail.trim() || null,
        contact_phone: clientContactPhone.trim() || null,
        fee_percentage: clientFee.trim() ? Number(clientFee) : null,
        notes: clientNotes.trim() || null,
      });
      clientName = "";
      clientWebsite = "";
      clientContactName = "";
      clientContactEmail = "";
      clientContactPhone = "";
      clientFee = "15";
      clientNotes = "";
      showClientForm = false;
    } catch (err) {
      ats.showNotice("error", `Could not create client: ${String(err)}`);
    } finally {
      savingClient = false;
    }
  }

  async function handleCreateJob(e: SubmitEvent) {
    e.preventDefault();
    const targetClientId = ats.selectedClientId ?? ats.clients[0]?.id;
    if (!targetClientId || !jobTitle.trim()) return;
    savingJob = true;
    try {
      await ats.createJob({
        client_id: targetClientId,
        title: jobTitle.trim(),
        department: jobDepartment.trim() || null,
        location: jobLocation.trim() || null,
        employment_type: jobType,
        salary_min: jobSalaryMin.trim() ? Number(jobSalaryMin) : null,
        salary_max: jobSalaryMax.trim() ? Number(jobSalaryMax) : null,
        currency: jobCurrency.trim() || "INR",
        description: jobDescription.trim() || null,
      });
      jobTitle = "";
      jobDepartment = "";
      jobLocation = "";
      jobType = "full_time";
      jobSalaryMin = "";
      jobSalaryMax = "";
      jobDescription = "";
      showJobForm = false;
    } catch (err) {
      ats.showNotice("error", `Could not create requisition: ${String(err)}`);
    } finally {
      savingJob = false;
    }
  }

  function formatSalary(min: number | null, max: number | null, currency: string): string {
    if (min === null && max === null) return "Competitive";
    if (currency === "INR") {
      const fmt = (v: number) => `₹${(v / 100000).toFixed(1).replace(/\.0$/, "")}L`;
      if (min !== null && max !== null) return `${fmt(min)} - ${fmt(max)}`;
      return min !== null ? `${fmt(min)}+` : `Up to ${fmt(max!)}`;
    }
    if (min !== null && max !== null) return `${currency} ${min.toLocaleString()} - ${max.toLocaleString()}`;
    return `${currency} ${(min ?? max ?? 0).toLocaleString()}`;
  }
</script>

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
        onclick={() => (showClientForm = !showClientForm)}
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
        <input
          required
          bind:value={clientName}
          placeholder="Client company name *"
          class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <div class="grid grid-cols-2 gap-2">
          <input
            bind:value={clientContactName}
            placeholder="Contact name"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
          <input
            bind:value={clientFee}
            type="number"
            step="0.5"
            placeholder="Fee %"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div class="grid grid-cols-2 gap-2">
          <input
            bind:value={clientContactEmail}
            placeholder="Contact email"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
          <input
            bind:value={clientContactPhone}
            placeholder="Phone"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <input
          bind:value={clientWebsite}
          placeholder="Website URL"
          class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <textarea
          rows="2"
          bind:value={clientNotes}
          placeholder="Account notes..."
          class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        ></textarea>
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
          class={`mb-1.5 flex w-full cursor-pointer flex-col gap-1 rounded-md border p-3 text-left transition ${
            active
              ? "border-blue bg-surface-0"
              : "border-surface-0 bg-base hover:border-surface-1"
          }`}
        >
          <div class="flex items-center justify-between gap-2">
            <span class="truncate text-sm font-semibold text-text">{client.name}</span>
            {#if client.fee_percentage !== null}
              <span class="rounded bg-surface-1 px-1.5 py-0.5 text-[10px] font-semibold text-green">
                {client.fee_percentage}% fee
              </span>
            {/if}
          </div>
          {#if client.contact_name || client.contact_email}
            <div class="truncate text-xs text-subtext-0">
              {client.contact_name ?? ""}
              {client.contact_name && client.contact_email ? "•" : ""}
              {client.contact_email ?? ""}
            </div>
          {/if}
          {#if client.notes}
            <p class="line-clamp-2 text-[11px] text-overlay-0">{client.notes}</p>
          {/if}
        </button>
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
            {selectedClient ? `${selectedClient.name} — Requisitions` : "All Open Requisitions"} ({ats.jobs.length})
          </span>
        </h2>
        <p class="text-[11px] text-overlay-0">
          Each requisition auto-provisions default Kanban stages (Applied → Hired)
        </p>
      </div>
      <button
        type="button"
        disabled={ats.clients.length === 0}
        onclick={() => (showJobForm = !showJobForm)}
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
        <div class="grid grid-cols-1 gap-2 sm:grid-cols-3">
          <input
            required
            bind:value={jobTitle}
            placeholder="Job title *"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none sm:col-span-2"
          />
          <select
            bind:value={jobType}
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text focus:border-blue focus:outline-none"
          >
            <option value="full_time">Full-time</option>
            <option value="contract">Contract</option>
            <option value="part_time">Part-time</option>
            <option value="internship">Internship</option>
          </select>
        </div>
        <div class="grid grid-cols-2 gap-2 sm:grid-cols-4">
          <input
            bind:value={jobDepartment}
            placeholder="Department"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
          <input
            bind:value={jobLocation}
            placeholder="Location"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
          <input
            bind:value={jobSalaryMin}
            type="number"
            placeholder="Min salary"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
          <input
            bind:value={jobSalaryMax}
            type="number"
            placeholder="Max salary"
            class="rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div class="flex gap-2">
          <input
            bind:value={jobCurrency}
            placeholder="Currency"
            class="w-24 rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text focus:border-blue focus:outline-none"
          />
          <input
            bind:value={jobDescription}
            placeholder="Short role summary / description..."
            class="flex-1 rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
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
          <div class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-surface-0 bg-base p-4">
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2">
                <h3 class="text-sm font-bold text-rosewater">{job.title}</h3>
                <span class="rounded bg-surface-0 px-2 py-0.5 text-[10px] font-semibold text-blue uppercase">
                  {job.status}
                </span>
                {#if client}
                  <span class="text-xs text-subtext-0">• {client.name}</span>
                {/if}
              </div>
              <div class="mt-1 flex flex-wrap items-center gap-3 text-xs text-subtext-0">
                <span>{job.department ?? "General"}</span>
                <span>• {job.location ?? "Remote"}</span>
                <span class="font-semibold text-green">
                  • {formatSalary(job.salary_min, job.salary_max, job.currency)}
                </span>
              </div>
              {#if job.description}
                <p class="mt-1.5 text-xs text-overlay-0">{job.description}</p>
              {/if}
            </div>

            <button
              type="button"
              onclick={() => void ats.jumpToBoard(job.client_id, job.id)}
              class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-blue/50 bg-surface-0 px-3 py-1.5 text-xs font-semibold text-blue transition hover:bg-blue hover:text-on-accent"
            >
              <span>Open Board</span>
              <ArrowRight class="size-3.5" />
            </button>
          </div>
        {/each}
      {/if}
    </div>
  </section>
</div>
