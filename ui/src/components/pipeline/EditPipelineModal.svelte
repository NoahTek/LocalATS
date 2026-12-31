<script lang="ts">
  import { X } from "@lucide/svelte";
  import { api, type CandidateBoardCard, type Job, type PipelineStage } from "../../lib/api";
  import { ats } from "../../lib/state.svelte";
  import Modal from "../Modal.svelte";
  import PipelineStageEditor, { type EditableStage } from "../PipelineStageEditor.svelte";
  import Select from "../Select.svelte";

  interface Props {
    job: Job;
    stages?: PipelineStage[];
    cards?: CandidateBoardCard[];
    onClose: () => void;
    onSaved?: () => Promise<void> | void;
  }

  let { job, stages, cards, onClose, onSaved }: Props = $props();

  const sourceStages = $derived(stages ?? ats.stages);
  let editStages = $state<EditableStage[]>(buildInitialStages());
  let saveAsClientDefault = $state(false);
  let savingPipeline = $state(false);
  let deleteMigrations = $state<{ stage_id: string; move_to_stage_id: string }[]>([]);
  let pendingDeleteStage = $state<{
    stage: EditableStage;
    index: number;
    moveToStageId: string;
  } | null>(null);

  const boardClient = $derived(ats.clients.find((c) => c.id === job.client_id));
  const queuedDeleteIds = $derived(new Set(deleteMigrations.map((m) => m.stage_id)));

  function buildInitialStages(): EditableStage[] {
    const initialStages = stages ?? ats.stages;
    const initialCards = cards ?? ats.boardCards;
    const cardCounts = new Map<string, number>();
    for (const card of initialCards) {
      cardCounts.set(card.stage_id, (cardCounts.get(card.stage_id) ?? 0) + 1);
    }
    return initialStages
      .filter(
        (s) => s.stage_type !== "applied" && s.stage_type !== "hired" && s.stage_type !== "rejected"
      )
      .map((s) => ({
        id: s.id,
        name: s.name,
        stage_type: s.stage_type,
        candidateCount: cardCounts.get(s.id) ?? 0,
      }));
  }

  function handleRemoveWithCandidates(stage: EditableStage, index: number) {
    const validTargets = sourceStages.filter(
      (s) => s.id !== stage.id && !queuedDeleteIds.has(s.id)
    );
    const appliedStage = validTargets.find((s) => s.stage_type === "applied");
    const prevStage = index > 0 ? editStages[index - 1] : null;
    const validPrevId =
      prevStage?.id && !queuedDeleteIds.has(prevStage.id) ? prevStage.id : null;
    const defaultTargetId = validPrevId ?? appliedStage?.id ?? validTargets[0]?.id ?? "";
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
      if (onSaved) {
        await onSaved();
      } else {
        await ats.selectJob(job.id);
      }
      if (saveAsClientDefault) {
        await ats.refreshClients();
      }
      onClose();
    } catch (err) {
      ats.showNotice("error", `Could not update pipeline: ${String(err)}`);
    } finally {
      savingPipeline = false;
    }
  }
</script>

<Modal {onClose} ariaLabelledBy="edit-pipeline-modal-title" class="max-w-lg">
  <div class="bg-base p-5">
    <div class="mb-4 flex items-center justify-between">
      <div>
        <h3 id="edit-pipeline-modal-title" class="text-sm font-semibold text-text">Edit Pipeline Stages</h3>
        <p class="text-xs text-subtext-0">{job.title}</p>
      </div>
      <button
        type="button"
        onclick={onClose}
        aria-label="Close"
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
              if (pendingDeleteStage && v) pendingDeleteStage.moveToStageId = v;
            }}
            options={sourceStages
              .filter(
                (s) => s.id !== pendingDeleteStage?.stage.id && !queuedDeleteIds.has(s.id)
              )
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
        onclick={onClose}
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
</Modal>
