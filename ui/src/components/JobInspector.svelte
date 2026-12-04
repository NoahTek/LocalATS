<script lang="ts">
  import {
    ArrowRight,
    BriefcaseBusiness,
    Building2,
    Pencil,
    SlidersHorizontal,
    Trash2,
    X,
  } from "@lucide/svelte";
  import { api, type EmploymentType, type JobStatus, type StageType } from "../lib/api";
  import {
    employmentLabel,
    formatDate,
    formatSalary,
    jobStatusBadgeClass,
  } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";
  import PipelineStageEditor, { type EditableStage } from "./PipelineStageEditor.svelte";

  const STAGE_BORDER: Record<StageType, string> = {
    applied: "border-overlay-0/60",
    screening: "border-sky/60",
    interview: "border-yellow/60",
    shortlisted: "border-mauve/60",
    offer: "border-peach/60",
    hired: "border-green/60",
    rejected: "border-red/60",
  };

  let editing = $state(false);
  let saving = $state(false);
  let confirmDelete = $state(false);

  let showEditPipeline = $state(false);
  let editStages = $state<EditableStage[]>([]);
  let saveAsClientDefault = $state(false);
  let savingPipeline = $state(false);
  let deleteMigrations = $state<{ stage_id: number; move_to_stage_id: number }[]>([]);
  let pendingDeleteStage = $state<{
    stage: EditableStage;
    index: number;
    moveToStageId: number;
  } | null>(null);

  function openEditPipeline() {
    if (!board) return;
    const cardCounts = new Map<number, number>();
    for (const card of board.cards) {
      cardCounts.set(card.stage_id, (cardCounts.get(card.stage_id) ?? 0) + 1);
    }
    editStages = board.stages
      .filter((s) => s.stage_type !== "applied" && s.stage_type !== "hired" && s.stage_type !== "rejected")
      .map((s) => ({
        id: s.id,
        name: s.name,
        stage_type: s.stage_type,
        candidateCount: cardCounts.get(s.id) ?? 0,
      }));
    deleteMigrations = [];
    pendingDeleteStage = null;
    saveAsClientDefault = false;
    showEditPipeline = true;
  }

  function handleRemoveWithCandidates(stage: EditableStage, index: number) {
    if (!board) return;
    const appliedStage = board.stages.find((s) => s.stage_type === "applied");
    const prevStage = index > 0 ? editStages[index - 1] : null;
    const defaultTargetId = (prevStage?.id ?? appliedStage?.id ?? board.stages[0]?.id) || 0;
    pendingDeleteStage = {
      stage,
      index,
      moveToStageId: defaultTargetId,
    };
  }

  function confirmDeleteStage() {
    if (!pendingDeleteStage) return;
    const { stage, index, moveToStageId } = pendingDeleteStage;
    if (stage.id) {
      deleteMigrations = [
        ...deleteMigrations,
        { stage_id: stage.id, move_to_stage_id: moveToStageId },
      ];
    }
    editStages = editStages.filter((_, i) => i !== index);
    pendingDeleteStage = null;
  }

  async function savePipelineChanges() {
    if (!job) return;
    savingPipeline = true;
    try {
      await api.updateJobPipeline(job.id, {
        stages: editStages.map((s) => ({
          id: s.id ?? null,
          name: s.name.trim() || s.stage_type,
          stage_type: s.stage_type,
        })),
        delete_stage_migrations: deleteMigrations,
        save_as_client_default: saveAsClientDefault,
      });
      await ats.openJobTab(job.id);
      if (ats.selectedJobId === job.id) {
        await ats.selectJob(job.id);
      }
      if (saveAsClientDefault) {
        await ats.refreshClients();
      }
      showEditPipeline = false;
    } catch (err) {
      ats.showNotice("error", `Could not update pipeline: ${String(err)}`);
    } finally {
      savingPipeline = false;
    }
  }

  let editClientId = $state(0);
  let editTitle = $state("");
  let editDepartment = $state("");
  let editLocation = $state("");
  let editEmploymentType = $state<EmploymentType>("full_time");
  let editStatus = $state<JobStatus>("open");
  let editSalaryMin = $state("");
  let editSalaryMax = $state("");
  let editCurrency = $state("INR");
  let editFee = $state("");
  let saveFeeAsDefault = $state(false);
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
    editFee = job.fee_percentage !== null && job.fee_percentage !== undefined ? String(job.fee_percentage) : "";
    saveFeeAsDefault = false;
    editDescription = job.description ?? "";
    editing = true;
  }

  $effect(() => {
    if (
      job &&
      ats.pendingEditTarget?.kind === "job" &&
      ats.pendingEditTarget.id === job.id
    ) {
      ats.pendingEditTarget = null;
      startEdit();
    }
  });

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
        fee_percentage: String(editFee ?? "").trim() ? Number(editFee) : null,
        save_fee_as_client_default: saveFeeAsDefault,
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
            class={`rounded px-1.5 py-0.5 text-[0.625rem] font-semibold uppercase ${jobStatusBadgeClass(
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
          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-surface-1 bg-mantle px-2 py-1 text-[0.6875rem] font-medium text-subtext-1 hover:border-blue hover:text-blue"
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
            class="cursor-pointer rounded-md bg-red px-2 py-1 text-[0.6875rem] font-bold text-on-accent hover:brightness-110"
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
          <div class="text-[0.6875rem] font-semibold tracking-wider text-blue uppercase">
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
          <div class="grid grid-cols-1 gap-2 sm:grid-cols-3">
            <input
              type="number"
              step="0.5"
              min="0"
              max="100"
              bind:value={editFee}
              placeholder="Fee % (optional)"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <label class="flex cursor-pointer items-center gap-2 text-xs text-subtext-1 sm:col-span-2">
              <input
                type="checkbox"
                bind:checked={saveFeeAsDefault}
                class="h-3.5 w-3.5 rounded border-surface-1 text-blue focus:ring-blue"
              />
              <span>Set as default fee for {ats.clients.find((c) => c.id === job.client_id)?.name ?? "this company"}</span>
            </label>
          </div>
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
              class="cursor-pointer rounded bg-surface-0 px-2.5 py-1 text-[0.6875rem] font-medium text-text hover:bg-surface-1"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving || !editTitle.trim()}
              class="cursor-pointer rounded bg-green px-3 py-1 text-[0.6875rem] font-bold text-on-accent hover:brightness-110 disabled:opacity-50"
            >
              {saving ? "Saving..." : "Save Job"}
            </button>
          </div>
        </form>
      {:else}
        <!-- Role Details -->
        <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
          <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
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
            {#if job.fee_percentage !== null && job.fee_percentage !== undefined}
              <div class="flex items-center justify-between gap-2">
                <dt class="text-overlay-0">Placement Fee</dt>
                <dd class="font-semibold text-green">{job.fee_percentage}%</dd>
              </div>
            {/if}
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
          <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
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
          <div class="mb-1.5 flex items-center justify-between">
            <span class="text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Active Pipeline ({board.cards.length})
            </span>
            <button
              type="button"
              onclick={openEditPipeline}
              class="flex cursor-pointer items-center gap-1 rounded border border-surface-0 bg-base px-2 py-0.5 text-[0.6875rem] text-subtext-1 hover:border-surface-1 hover:text-text"
            >
              <SlidersHorizontal class="h-3 w-3" />
              Edit
            </button>
          </div>
          {#if board.stages.length > 0}
            <div class="mb-2.5 flex flex-wrap gap-1.5">
              {#each board.stages as stage (stage.id)}
                {@const count = board.cards.filter((c) => c.stage_id === stage.id).length}
                <span class="rounded border {STAGE_BORDER[stage.stage_type] ?? 'border-surface-0'} bg-base px-2 py-0.5 text-[0.6875rem] text-subtext-1">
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
                    <div class="truncate text-[0.6875rem] text-overlay-0">
                      {card.current_title ?? card.current_company ?? "Candidate"}
                    </div>
                  </div>
                  <span class="shrink-0 rounded bg-surface-0 px-2 py-0.5 text-[0.625rem] font-semibold text-blue">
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

{#if showEditPipeline && job && board}
  {@const boardClient = ats.clients.find((c) => c.id === job.client_id)}
  <div class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4">
    <div class="w-full max-w-lg rounded-lg border border-surface-1 bg-base p-5 shadow-xl">
      <div class="mb-4 flex items-center justify-between">
        <div>
          <h3 class="text-sm font-semibold text-text">Edit Pipeline Stages</h3>
          <p class="text-xs text-subtext-0">{job.title}</p>
        </div>
        <button
          type="button"
          onclick={() => (showEditPipeline = false)}
          class="rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-text"
        >
          <X class="h-4 w-4" />
        </button>
      </div>

      {#if pendingDeleteStage}
        <div class="mb-4 rounded-md border border-yellow/40 bg-yellow/10 p-3 text-xs">
          <p class="font-medium text-text">
            "{pendingDeleteStage.stage.name}" has {pendingDeleteStage.stage.candidateCount} candidate(s).
          </p>
          <p class="mt-1 text-subtext-1">Move them to which stage before deleting?</p>
          <div class="mt-2.5 flex items-center gap-2">
            <select
              bind:value={pendingDeleteStage.moveToStageId}
              class="flex-1 rounded border border-surface-1 bg-mantle px-2 py-1 text-xs text-text focus:outline-none"
            >
              {#each board.stages.filter((s) => s.id !== pendingDeleteStage?.stage.id) as s}
                <option value={s.id}>{s.name}</option>
              {/each}
            </select>
            <button
              type="button"
              onclick={confirmDeleteStage}
              class="rounded bg-red px-2.5 py-1 font-medium text-on-accent hover:brightness-110"
            >
              Move & Delete
            </button>
            <button
              type="button"
              onclick={() => (pendingDeleteStage = null)}
              class="rounded bg-surface-0 px-2.5 py-1 text-subtext-1 hover:bg-surface-1"
            >
              Cancel
            </button>
          </div>
        </div>
      {/if}

      <PipelineStageEditor
        bind:stages={editStages}
        bind:saveAsClientDefault={saveAsClientDefault}
        clientName={boardClient?.name ?? null}
        onRemoveWithCandidates={handleRemoveWithCandidates}
      />

      <div class="mt-5 flex justify-end gap-2">
        <button
          type="button"
          onclick={() => (showEditPipeline = false)}
          class="rounded border border-surface-1 px-3 py-1.5 text-xs text-subtext-1 hover:bg-surface-0"
        >
          Cancel
        </button>
        <button
          type="button"
          onclick={savePipelineChanges}
          disabled={savingPipeline || pendingDeleteStage !== null}
          class="rounded bg-blue px-4 py-1.5 text-xs font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
        >
          {savingPipeline ? "Saving..." : "Save Pipeline"}
        </button>
      </div>
    </div>
  </div>
{/if}
