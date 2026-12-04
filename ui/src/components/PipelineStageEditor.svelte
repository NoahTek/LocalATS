<script lang="ts">
  import type { StageType } from "../lib/api";

  export interface EditableStage {
    id?: number | null;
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

  let newStageType = $state<StageType>("interview");

  function addStage(type: StageType = newStageType) {
    const label = MIDDLE_TYPES.find((t) => t.value === type)?.label ?? "Stage";
    const existingCount = stages.filter((s) => s.stage_type === type).length;
    const name = existingCount > 0 ? `${label} ${existingCount + 1}` : label;
    stages = [...stages, { id: null, name, stage_type: type, candidateCount: 0 }];
  }

  function moveStage(index: number, dir: -1 | 1) {
    const target = index + dir;
    if (target < 0 || target >= stages.length) return;
    const copy = [...stages];
    const [item] = copy.splice(index, 1);
    copy.splice(target, 0, item);
    stages = copy;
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
    <span class="rounded bg-muted px-1.5 py-0.5 text-[10px] uppercase tracking-wide">Locked</span>
  </div>

  <!-- Customizable middle stages -->
  <div class="space-y-1.5">
    {#each stages as stage, idx (idx)}
      <div class="flex items-center gap-2 rounded-md border {STAGE_BORDER[stage.stage_type] ?? 'border-border'} bg-card px-2.5 py-1.5">
        <select
          bind:value={stage.stage_type}
          class="rounded border border-transparent bg-surface-0/60 px-2 py-1 text-xs text-foreground focus:border-primary focus:outline-none"
          aria-label="Stage type"
        >
          {#each MIDDLE_TYPES as t}
            <option value={t.value}>{t.label}</option>
          {/each}
        </select>

        <input
          type="text"
          bind:value={stage.name}
          placeholder="Stage name"
          class="min-w-0 flex-1 rounded border border-transparent bg-transparent px-2 py-1 text-xs text-foreground focus:border-primary focus:bg-background focus:outline-none"
        />

        {#if (stage.candidateCount ?? 0) > 0}
          <span
            class="shrink-0 rounded-full bg-primary/10 px-2 py-0.5 text-[10px] font-medium text-primary"
            title="{stage.candidateCount} candidate(s) in this stage"
          >
            {stage.candidateCount}
          </span>
        {/if}

        <div class="flex items-center gap-0.5">
          <button
            type="button"
            onclick={() => moveStage(idx, -1)}
            disabled={idx === 0}
            class="rounded p-1 text-xs text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-30"
            title="Move up"
          >
            ↑
          </button>
          <button
            type="button"
            onclick={() => moveStage(idx, 1)}
            disabled={idx === stages.length - 1}
            class="rounded p-1 text-xs text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-30"
            title="Move down"
          >
            ↓
          </button>
          <button
            type="button"
            onclick={() => removeStage(idx)}
            class="rounded p-1 text-xs text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
            title="Remove stage"
          >
            ✕
          </button>
        </div>
      </div>
    {/each}
  </div>

  <!-- Add stage controls -->
  <div class="flex items-center">
    <div class="inline-flex items-center overflow-hidden rounded border {STAGE_BORDER[newStageType] ?? 'border-border'} bg-background focus-within:ring-1 {STAGE_RING[newStageType] ?? 'focus-within:ring-primary'}">
      <select
        bind:value={newStageType}
        class="bg-transparent px-2.5 py-1 text-xs text-foreground focus:outline-none"
        aria-label="New stage type"
      >
        {#each MIDDLE_TYPES as t}
          <option value={t.value}>{t.label}</option>
        {/each}
      </select>
      <button
        type="button"
        onclick={() => addStage(newStageType)}
        class="border-l {STAGE_BORDER[newStageType] ?? 'border-border'} px-2.5 py-1 text-xs font-semibold text-muted-foreground hover:bg-muted hover:text-foreground"
        title="Add stage"
        aria-label="Add stage"
      >
        +
      </button>
    </div>
  </div>

  <!-- Locked terminal stages -->
  <div class="grid grid-cols-2 gap-2">
    <div class="flex items-center justify-between rounded-md border {STAGE_BORDER.hired} bg-muted/40 px-3 py-1.5 text-xs text-muted-foreground">
      <span class="font-medium text-foreground/80">Hired</span>
      <span class="rounded bg-muted px-1.5 py-0.5 text-[10px] uppercase tracking-wide">Locked</span>
    </div>
    <div class="flex items-center justify-between rounded-md border {STAGE_BORDER.rejected} bg-muted/40 px-3 py-1.5 text-xs text-muted-foreground">
      <span class="font-medium text-foreground/80">Rejected</span>
      <span class="rounded bg-muted px-1.5 py-0.5 text-[10px] uppercase tracking-wide">Locked</span>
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
