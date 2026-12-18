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
  import { api, type StageType } from "../lib/api";
  import {
    employmentLabel,
    formatDate,
    formatSalary,
    jobStatusBadgeClass,
  } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";
  import PipelineStageEditor, { type EditableStage } from "./PipelineStageEditor.svelte";
  import Select from "./Select.svelte";

  const STAGE_BORDER: Record<StageType, string> = {
    applied: "border-overlay-0/60",
    screening: "border-sky/60",
    interview: "border-yellow/60",
    shortlisted: "border-mauve/60",
    offer: "border-peach/60",
    hired: "border-green/60",
    rejected: "border-red/60",
  };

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

  const job = $derived(ats.inspectedJob);
  const parentClient = $derived(
    job ? (ats.clients.find((c) => c.id === job.client_id) ?? null) : null
  );
  const board = $derived(job ? (ats.jobBoardsCache[job.id] ?? null) : null);
  const notes = $derived(job ? (ats.jobNotesCache[job.id] ?? []) : []);

  $effect(() => {
    void ats.inspectedJobId;
    confirmDelete = false;
  });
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
  </div>

  <!-- Job Body -->
  <div class="flex-1 overflow-y-auto p-4">
    <div class="flex flex-col gap-4">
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

      <!-- Description -->
      {#if job.description}
        <div class="rounded-lg border border-surface-0 bg-base p-3">
          <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Description
          </div>
          <p class="whitespace-pre-wrap [overflow-wrap:anywhere] text-xs leading-relaxed text-subtext-1">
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
        enablePinning={true}
        onAdd={(content, _appId, pinned) => ats.addJobNote(job.id, content, pinned)}
        onUpdate={(noteId, content, _appId, pinned) => ats.updateJobNote(job.id, noteId, content, pinned)}
        onDelete={(noteId) => ats.deleteJobNote(job.id, noteId)}
      />
    </div>
  </div>
{/if}

{#if job}
  <!-- Job Footer Actions -->
  <div class="@container border-t border-surface-0 bg-base p-3">
    <div class="grid grid-cols-2 gap-2 @[460px]:flex @[460px]:items-center @[460px]:justify-between">
      <div class="contents @[460px]:order-2 @[460px]:flex @[460px]:items-center @[460px]:gap-2">
        <button
          type="button"
          onclick={() => void ats.jumpToBoard(job.client_id, job.id)}
          class="col-span-2 inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md bg-green px-2.5 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110 @[460px]:order-2 @[460px]:px-3.5"
        >
          <span>Board</span>
          <ArrowRight class="size-3.5" />
        </button>

        <button
          type="button"
          onclick={() => ats.openJobModal({ job })}
          class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue @[460px]:order-1 @[460px]:px-3"
        >
          <Pencil class="size-3.5" />
          <span>Edit</span>
        </button>
      </div>

      {#if confirmDelete}
        <button
          type="button"
          onclick={() => void ats.deleteJob(job.id)}
          class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md bg-red px-2.5 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110 @[460px]:order-1 @[460px]:px-3"
        >
          <Trash2 class="size-3.5" />
          <span>Confirm?</span>
        </button>
      {:else}
        <button
          type="button"
          onclick={() => (confirmDelete = true)}
          class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border border-red/30 bg-red/10 px-2.5 py-1.5 text-xs font-medium text-red transition hover:bg-red/20 @[460px]:order-1 @[460px]:px-3"
          title="Delete requisition"
          aria-label="Delete requisition"
        >
          <Trash2 class="size-3.5" />
          <span>Delete</span>
        </button>
      {/if}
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
            <Select
              ariaLabel="Move candidates to stage"
              class="flex-1"
              value={String(pendingDeleteStage.moveToStageId ?? "")}
              onchange={(v) => {
                if (pendingDeleteStage && v) pendingDeleteStage.moveToStageId = Number(v);
              }}
              options={board.stages
                .filter((s) => s.id !== pendingDeleteStage?.stage.id)
                .map((s) => ({ value: String(s.id), label: s.name }))}
            />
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
