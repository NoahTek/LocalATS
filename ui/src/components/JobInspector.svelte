<script lang="ts">
  import {
    ArrowRight,
    BriefcaseBusiness,
    Building2,
    Pencil,
    Trash2,
    X,
  } from "@lucide/svelte";
  import type { EmploymentType, JobStatus } from "../lib/api";
  import {
    employmentLabel,
    formatDate,
    formatSalary,
    jobStatusBadgeClass,
  } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";

  let editing = $state(false);
  let saving = $state(false);
  let confirmDelete = $state(false);

  let editClientId = $state(0);
  let editTitle = $state("");
  let editDepartment = $state("");
  let editLocation = $state("");
  let editEmploymentType = $state<EmploymentType>("full_time");
  let editStatus = $state<JobStatus>("open");
  let editSalaryMin = $state("");
  let editSalaryMax = $state("");
  let editCurrency = $state("INR");
  let editDescription = $state("");

  const job = $derived(ats.inspectedJob);
  const parentClient = $derived(
    job ? (ats.clients.find((c) => c.id === job.client_id) ?? null) : null
  );
  const board = $derived(job ? (ats.jobBoardsCache[job.id] ?? null) : null);
  const notes = $derived(job ? (ats.jobNotesCache[job.id] ?? []) : []);

  $effect(() => {
    void ats.inspectedJobId;
    editing = false;
    confirmDelete = false;
  });

  function startEdit() {
    if (!job) return;
    editClientId = job.client_id;
    editTitle = job.title;
    editDepartment = job.department ?? "";
    editLocation = job.location ?? "";
    editEmploymentType = job.employment_type;
    editStatus = job.status;
    editSalaryMin = job.salary_min !== null ? String(job.salary_min) : "";
    editSalaryMax = job.salary_max !== null ? String(job.salary_max) : "";
    editCurrency = job.currency || "INR";
    editDescription = job.description ?? "";
    editing = true;
  }

  function parseOptionalNumber(raw: string): number | null {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    const n = Number(trimmed);
    return Number.isFinite(n) ? n : null;
  }

  async function saveEdit(e: SubmitEvent) {
    e.preventDefault();
    if (!job || !editTitle.trim()) return;
    saving = true;
    try {
      await ats.updateJob(job.id, {
        client_id: editClientId || job.client_id,
        title: editTitle.trim(),
        department: editDepartment.trim() || null,
        location: editLocation.trim() || null,
        employment_type: editEmploymentType,
        status: editStatus,
        salary_min: parseOptionalNumber(editSalaryMin),
        salary_max: parseOptionalNumber(editSalaryMax),
        currency: editCurrency.trim() || "INR",
        description: editDescription.trim() || null,
      });
      editing = false;
    } finally {
      saving = false;
    }
  }
</script>

{#if !job}
  <div class="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
    <div class="flex h-10 w-10 items-center justify-center rounded-full bg-surface-0 text-green">
      <BriefcaseBusiness class="size-5" />
    </div>
    <h2 class="text-sm font-semibold text-text">No Job Selected</h2>
    <p class="text-xs leading-relaxed text-overlay-0">
      Click any job requisition in Clients & Jobs to inspect its details, pipeline stages, and notes.
    </p>
  </div>
{:else}
  <!-- Job Header -->
  <div class="border-b border-surface-0 bg-base p-4">
    <div class="flex items-start justify-between gap-2">
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-1.5">
          <h2 class="truncate text-base font-bold text-rosewater">{job.title}</h2>
          <span
            class={`rounded px-1.5 py-0.5 text-[10px] font-semibold uppercase ${jobStatusBadgeClass(
              job.status
            )}`}
          >
            {job.status}
          </span>
        </div>
        {#if parentClient}
          <button
            type="button"
            onclick={() => void ats.openClientTab(parentClient.id, { focus: true })}
            class="mt-0.5 inline-flex cursor-pointer items-center gap-1 text-xs text-blue hover:underline"
          >
            <Building2 class="size-3" />
            <span>{parentClient.name}</span>
          </button>
        {/if}
      </div>

      <div class="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          onclick={() => (editing ? (editing = false) : startEdit())}
          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-surface-1 bg-mantle px-2 py-1 text-[11px] font-medium text-subtext-1 hover:border-blue hover:text-blue"
        >
          {#if editing}
            <X class="size-3" />
            <span>Cancel</span>
          {:else}
            <Pencil class="size-3" />
            <span>Edit</span>
          {/if}
        </button>

        {#if confirmDelete}
          <button
            type="button"
            onclick={() => void ats.deleteJob(job.id)}
            class="cursor-pointer rounded-md bg-red px-2 py-1 text-[11px] font-bold text-on-accent hover:brightness-110"
          >
            Confirm?
          </button>
        {:else}
          <button
            type="button"
            onclick={() => (confirmDelete = true)}
            class="cursor-pointer rounded-md border border-surface-1 bg-mantle p-1.5 text-red hover:border-red/60 hover:bg-red/10"
            title="Delete requisition"
            aria-label="Delete requisition"
          >
            <Trash2 class="size-3.5" />
          </button>
        {/if}

        <button
          type="button"
          onclick={() => void ats.jumpToBoard(job.client_id, job.id)}
          class="inline-flex cursor-pointer items-center gap-1 rounded-md bg-green px-2.5 py-1 text-xs font-bold text-on-accent transition hover:brightness-110"
        >
          <span>Board</span>
          <ArrowRight class="size-3" />
        </button>
      </div>
    </div>
  </div>

  <!-- Job Body -->
  <div class="flex-1 overflow-y-auto p-4">
    <div class="flex flex-col gap-4">
      {#if editing}
        <form
          onsubmit={saveEdit}
          class="flex flex-col gap-2 rounded-lg border border-blue/40 bg-base p-3 text-xs"
        >
          <div class="text-[11px] font-semibold tracking-wider text-blue uppercase">
            Edit Requisition
          </div>
          <select
            aria-label="Client"
            bind:value={editClientId}
            class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
          >
            {#each ats.clients as client (client.id)}
              <option value={client.id}>{client.name}</option>
            {/each}
          </select>
          <input
            required
            bind:value={editTitle}
            placeholder="Job title *"
            class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
          />
          <div class="grid grid-cols-2 gap-2">
            <input
              bind:value={editDepartment}
              placeholder="Department"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <input
              bind:value={editLocation}
              placeholder="Location"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <select
              aria-label="Employment type"
              bind:value={editEmploymentType}
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            >
              <option value="full_time">Full-time</option>
              <option value="contract">Contract</option>
              <option value="part_time">Part-time</option>
              <option value="internship">Internship</option>
            </select>
            <select
              aria-label="Status"
              bind:value={editStatus}
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            >
              <option value="open">Open</option>
              <option value="draft">Draft</option>
              <option value="closed">Closed</option>
            </select>
            <input
              type="number"
              bind:value={editSalaryMin}
              placeholder="Min salary"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <input
              type="number"
              bind:value={editSalaryMax}
              placeholder="Max salary"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
          </div>
          <input
            bind:value={editCurrency}
            placeholder="Currency (e.g. INR, USD)"
            class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
          />
          <textarea
            rows="3"
            bind:value={editDescription}
            placeholder="Role summary / description..."
            class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
          ></textarea>
          <div class="flex justify-end gap-2">
            <button
              type="button"
              onclick={() => (editing = false)}
              class="cursor-pointer rounded bg-surface-0 px-2.5 py-1 text-[11px] font-medium text-text hover:bg-surface-1"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving || !editTitle.trim()}
              class="cursor-pointer rounded bg-green px-3 py-1 text-[11px] font-bold text-on-accent hover:brightness-110 disabled:opacity-50"
            >
              {saving ? "Saving..." : "Save Job"}
            </button>
          </div>
        </form>
      {:else}
        <!-- Role Details -->
        <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
          <div class="mb-2 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
            Requisition Details
          </div>
          <dl class="space-y-1.5">
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Department</dt>
              <dd class="text-subtext-1">{job.department ?? "General"}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Location</dt>
              <dd class="text-subtext-1">{job.location ?? "Remote"}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Type</dt>
              <dd class="text-subtext-1">{employmentLabel(job.employment_type)}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Compensation</dt>
              <dd class="font-semibold text-green">
                {formatSalary(job.salary_min, job.salary_max, job.currency)}
              </dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Created</dt>
              <dd class="text-subtext-0">{formatDate(job.created_at)}</dd>
            </div>
          </dl>
        </div>
      {/if}

      <!-- Description -->
      {#if job.description}
        <div class="rounded-lg border border-surface-0 bg-base p-3">
          <div class="mb-1 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
            Description
          </div>
          <p class="whitespace-pre-wrap text-xs leading-relaxed text-subtext-1">
            {job.description}
          </p>
        </div>
      {/if}

      <!-- Pipeline Snapshot -->
      {#if board}
        <div>
          <div class="mb-1.5 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
            Active Pipeline ({board.cards.length})
          </div>
          {#if board.stages.length > 0}
            <div class="mb-2.5 flex flex-wrap gap-1.5">
              {#each board.stages as stage (stage.id)}
                {@const count = board.cards.filter((c) => c.stage_id === stage.id).length}
                <span class="rounded border border-surface-0 bg-base px-2 py-0.5 text-[11px] text-subtext-1">
                  {stage.name}: <strong class="text-blue">{count}</strong>
                </span>
              {/each}
            </div>
          {/if}
          {#if board.cards.length === 0}
            <p class="text-xs text-overlay-0">No active candidates in this pipeline yet.</p>
          {:else}
            <div class="space-y-1.5">
              {#each board.cards as card (card.application_id)}
                {@const stageName =
                  board.stages.find((s) => s.id === card.stage_id)?.name ?? "Active"}
                <button
                  type="button"
                  onclick={() => void ats.openCandidateTab(card.candidate_profile_id, { focus: true })}
                  class="flex w-full cursor-pointer items-center justify-between gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-left text-xs transition hover:border-blue/60"
                >
                  <div class="min-w-0">
                    <div class="truncate font-semibold text-rosewater">{card.full_name}</div>
                    <div class="truncate text-[11px] text-overlay-0">
                      {card.current_title ?? card.current_company ?? "Candidate"}
                    </div>
                  </div>
                  <span class="shrink-0 rounded bg-surface-0 px-2 py-0.5 text-[10px] font-semibold text-blue">
                    {stageName}
                  </span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}

      <!-- Timestamped Job Notes -->
      <NotesLog
        title="Job Notes"
        placeholder="Add hiring manager feedback, intake notes, compensation flexibility..."
        entityKey={job.id}
        {notes}
        onAdd={(content) => ats.addJobNote(job.id, content)}
        onUpdate={(noteId, content) => ats.updateJobNote(job.id, noteId, content)}
        onDelete={(noteId) => ats.deleteJobNote(job.id, noteId)}
      />
    </div>
  </div>
{/if}
