<script lang="ts">
  import { ChevronDown, ChevronUp, GripVertical, X } from "@lucide/svelte";
  import Select from "./Select.svelte";
  import type { StageType } from "../lib/api";

  export interface EditableStage {
    id?: string | null;
    name: string;
    stage_type: StageType;
    candidateCount?: number;
  }

  const MIDDLE_TYPES: { value: StageType; label: string }[] = [
    { value: "screening", label: "Screening" },
    { value: "interview", label: "Interview" },
    { value: "shortlisted", label: "Shortlisted" },
    { value: "offer", label: "Offer" },
  ];

  const STAGE_BORDER: Record<StageType, string> = {
    applied: "border-overlay-0/60",
    screening: "border-sky/60",
    interview: "border-yellow/60",
    shortlisted: "border-mauve/60",
    offer: "border-peach/60",
    hired: "border-green/60",
    rejected: "border-red/60",
  };

  const STAGE_RING: Record<StageType, string> = {
    applied: "focus-within:ring-overlay-0",
    screening: "focus-within:ring-sky",
    interview: "focus-within:ring-yellow",
    shortlisted: "focus-within:ring-mauve",
    offer: "focus-within:ring-peach",
    hired: "focus-within:ring-green",
    rejected: "focus-within:ring-red",
  };

  const STAGE_DROP_RING: Record<StageType, string> = {
    applied: "ring-overlay-0",
    screening: "ring-sky",
    interview: "ring-yellow",
    shortlisted: "ring-mauve",
    offer: "ring-peach",
    hired: "ring-green",
    rejected: "ring-red",
  };

  let {
    stages = $bindable<EditableStage[]>([]),
    saveAsClientDefault = $bindable(false),
    clientName = null,
    onRemoveWithCandidates,
  }: {
    stages: EditableStage[];
    saveAsClientDefault?: boolean;
    clientName?: string | null;
    onRemoveWithCandidates?: (stage: EditableStage, index: number) => void;
  } = $props();

  function firstUnusedType(list: EditableStage[]): StageType {
    const used = new Set(list.map((s) => s.stage_type));
    return MIDDLE_TYPES.find((t) => !used.has(t.value))?.value ?? "interview";
  }

  let newStageType = $state<StageType>("interview");
  let didInitNewStageType = false;
  let dragIndex = $state<number | null>(null);
  let dragOverIndex = $state<number | null>(null);
  let reorderAnnouncement = $state("");

  $effect(() => {
    if (!didInitNewStageType) {
      newStageType = firstUnusedType(stages);
      didInitNewStageType = true;
    }
  });

  function addStage(type: StageType = newStageType) {
    const label = MIDDLE_TYPES.find((t) => t.value === type)?.label ?? "Stage";
    const existingCount = stages.filter((s) => s.stage_type === type).length;
    const name = existingCount > 0 ? `${label} ${existingCount + 1}` : label;
    const next = [...stages, { id: null, name, stage_type: type, candidateCount: 0 }];
    stages = next;
    newStageType = firstUnusedType(next);
  }

  function moveStage(fromIndex: number, toIndex: number) {
    if (toIndex < 0 || toIndex >= stages.length || fromIndex === toIndex) return;
    const copy = [...stages];
    const [item] = copy.splice(fromIndex, 1);
    copy.splice(toIndex, 0, item);
    stages = copy;
    const label = item.name.trim() || "Stage";
    reorderAnnouncement = `Moved ${label} to position ${toIndex + 1} of ${copy.length}`;
  }

  function handleDrop(targetIndex: number) {
    if (dragIndex !== null && dragIndex !== targetIndex) {
      moveStage(dragIndex, targetIndex);
    }
    dragIndex = null;
    dragOverIndex = null;
  }

  function removeStage(index: number) {
    const stage = stages[index];
    if ((stage.candidateCount ?? 0) > 0 && onRemoveWithCandidates) {
      onRemoveWithCandidates(stage, index);
      return;
    }
    stages = stages.filter((_, i) => i !== index);
  }
</script>

<div class="space-y-2.5">
  <!-- Locked entry stage -->
  <div class="flex items-center justify-between rounded-md border {STAGE_BORDER.applied} bg-muted/40 px-3 py-1.5 text-xs text-muted-foreground">
    <span class="font-medium text-foreground/80">Applied</span>
    <span class="rounded bg-muted px-1.5 py-0.5 text-[0.625rem] uppercase tracking-wide">Locked</span>
  </div>

  <div class="sr-only" role="status" aria-live="polite">
    {reorderAnnouncement}
  </div>

  <!-- Customizable middle stages -->
  <div class="space-y-1.5">
    {#each stages as stage, idx (idx)}
      <div
        ondragover={(e) => {
          e.preventDefault();
          dragOverIndex = idx;
        }}
        ondrop={(e) => {
          e.preventDefault();
          handleDrop(idx);
        }}
        class="flex items-center gap-2 rounded-md border {STAGE_BORDER[stage.stage_type] ?? 'border-border'} bg-card px-2.5 py-1.5 transition {dragOverIndex === idx && dragIndex !== idx ? `ring-1 ${STAGE_DROP_RING[stage.stage_type] ?? 'ring-primary'}` : ''} {dragIndex === idx ? 'opacity-50' : ''}"
        role="listitem"
      >
        <button
          type="button"
          draggable="true"
          ondragstart={(e) => {
            dragIndex = idx;
            if (e.dataTransfer) {
              e.dataTransfer.effectAllowed = "move";
              e.dataTransfer.setData("text/plain", String(idx));
            }
          }}
          ondragend={() => {
            dragIndex = null;
            dragOverIndex = null;
          }}
          class="shrink-0 cursor-grab rounded p-0.5 text-muted-foreground hover:text-foreground active:cursor-grabbing"
          title="Drag to reorder"
          aria-label={`Drag to reorder ${stage.name || "stage"}`}
        >
          <GripVertical class="size-3.5" />
        </button>
        <Select
          bind:value={stage.stage_type}
          ariaLabel="Stage type"
          class="w-32"
          options={MIDDLE_TYPES}
        />

        <input
          type="text"
          bind:value={stage.name}
          placeholder="Stage name"
          class="min-w-0 flex-1 rounded border border-surface-1/60 bg-base/40 px-2 py-1 text-xs text-foreground hover:border-surface-2 focus:border-primary focus:bg-background focus:outline-none"
        />

        {#if (stage.candidateCount ?? 0) > 0}
          <span
            class="shrink-0 rounded-full bg-primary/10 px-2 py-0.5 text-[0.625rem] font-medium text-primary"
            title="{stage.candidateCount} candidate(s) in this stage"
          >
            {stage.candidateCount}
          </span>
        {/if}

        <div class="flex shrink-0 items-center gap-0.5">
          <button
            type="button"
            disabled={idx === 0}
            onclick={() => moveStage(idx, idx - 1)}
            class="rounded p-1 text-muted-foreground hover:bg-surface-0 hover:text-foreground disabled:cursor-not-allowed disabled:opacity-40"
            title="Move stage up"
            aria-label={`Move ${stage.name || "stage"} up`}
          >
            <ChevronUp class="size-3.5" />
          </button>
          <button
            type="button"
            disabled={idx === stages.length - 1}
            onclick={() => moveStage(idx, idx + 1)}
            class="rounded p-1 text-muted-foreground hover:bg-surface-0 hover:text-foreground disabled:cursor-not-allowed disabled:opacity-40"
            title="Move stage down"
            aria-label={`Move ${stage.name || "stage"} down`}
          >
            <ChevronDown class="size-3.5" />
          </button>
          <button
            type="button"
            onclick={() => removeStage(idx)}
            class="rounded p-1 text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
            title="Remove stage"
            aria-label="Remove stage"
          >
            <X class="size-3.5" />
          </button>
        </div>
      </div>
    {/each}
  </div>

  <!-- Add stage controls -->
  <div class="flex items-center justify-center">
    <div class="inline-flex items-center gap-2 rounded-md border border-dashed {STAGE_BORDER[newStageType] ?? 'border-border'} bg-card/60 px-2.5 py-1.5 focus-within:ring-1 {STAGE_RING[newStageType] ?? 'focus-within:ring-primary'}">
      <Select
        bind:value={newStageType}
        ariaLabel="New stage type"
        class="w-32"
        options={MIDDLE_TYPES}
      />
      <button
        type="button"
        onclick={() => addStage(newStageType)}
        class="rounded border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-text hover:border-surface-2 hover:bg-surface-0"
        title="Add stage"
        aria-label="Add stage"
      >
        + Add
      </button>
    </div>
  </div>

  <!-- Locked terminal stages -->
  <div class="grid grid-cols-2 gap-2">
    <div class="flex items-center justify-between rounded-md border {STAGE_BORDER.hired} bg-muted/40 px-3 py-1.5 text-xs text-muted-foreground">
      <span class="font-medium text-foreground/80">Hired</span>
      <span class="rounded bg-muted px-1.5 py-0.5 text-[0.625rem] uppercase tracking-wide">Locked</span>
    </div>
    <div class="flex items-center justify-between rounded-md border {STAGE_BORDER.rejected} bg-muted/40 px-3 py-1.5 text-xs text-muted-foreground">
      <span class="font-medium text-foreground/80">Rejected</span>
      <span class="rounded bg-muted px-1.5 py-0.5 text-[0.625rem] uppercase tracking-wide">Locked</span>
    </div>
  </div>

  {#if clientName !== undefined}
    <label class="flex items-center gap-2 pt-1 text-xs text-muted-foreground cursor-pointer select-none">
      <input
        type="checkbox"
        bind:checked={saveAsClientDefault}
        class="h-3.5 w-3.5 rounded border-border text-primary focus:ring-primary"
      />
      <span>
        Set as default pipeline for {clientName ? clientName : "this company"}
      </span>
    </label>
  {/if}
</div>
