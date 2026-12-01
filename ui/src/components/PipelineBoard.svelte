<script lang="ts">
  import type { CandidateBoardCard, StageType } from "../lib/api";
  import { ats } from "../lib/state.svelte";

  let draggingApplicationId = $state<number | null>(null);
  let dragOverStageId = $state<number | null>(null);

  const stageStyles: Record<StageType, { bar: string; dot: string }> = {
    applied: { bar: "bg-blue", dot: "bg-blue" },
    screening: { bar: "bg-sky", dot: "bg-sky" },
    interview: { bar: "bg-yellow", dot: "bg-yellow" },
    shortlisted: { bar: "bg-mauve", dot: "bg-mauve" },
    offer: { bar: "bg-peach", dot: "bg-peach" },
    hired: { bar: "bg-green", dot: "bg-green" },
    rejected: { bar: "bg-red", dot: "bg-red" },
  };

  function cardsForStage(stageId: number): CandidateBoardCard[] {
    return ats.boardCards.filter((c) => c.stage_id === stageId);
  }

  function nextStageId(currentStageId: number): number | null {
    const idx = ats.stages.findIndex((s) => s.id === currentStageId);
    if (idx >= 0 && idx + 1 < ats.stages.length) {
      return ats.stages[idx + 1].id;
    }
    return null;
  }

  function parseTags(tags: string | null): string[] {
    if (!tags) return [];
    return tags
      .split(",")
      .map((t) => t.trim())
      .filter(Boolean)
      .slice(0, 3);
  }

  function handleDragStart(e: DragEvent, card: CandidateBoardCard) {
    draggingApplicationId = card.application_id;
    if (e.dataTransfer) {
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData("text/plain", String(card.application_id));
    }
  }

  function handleDragEnd() {
    draggingApplicationId = null;
    dragOverStageId = null;
  }

  function handleDragOver(e: DragEvent, stageId: number) {
    if (draggingApplicationId === null) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    dragOverStageId = stageId;
  }

  async function handleDrop(e: DragEvent, targetStageId: number) {
    e.preventDefault();
    const raw = e.dataTransfer?.getData("text/plain");
    const appId = draggingApplicationId ?? (raw ? Number(raw) : null);
    draggingApplicationId = null;
    dragOverStageId = null;
    if (!appId) return;

    const existing = ats.boardCards.find((c) => c.application_id === appId);
    if (existing && existing.stage_id === targetStageId) return;

    await ats.moveCardToStage(appId, targetStageId, 0);
  }
</script>

{#if ats.stages.length === 0}
  <div class="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center">
    <p class="text-sm font-medium text-subtext-0">
      No pipeline stages configured for this requisition.
    </p>
    <p class="text-xs text-overlay-0">
      Select or create a job requisition in Clients & Jobs to open its Kanban pipeline.
    </p>
  </div>
{:else}
  <div class="flex h-full flex-1 gap-3.5 overflow-x-auto p-4">
    {#each ats.stages as stage (stage.id)}
      {@const stageCards = cardsForStage(stage.id)}
      {@const style = stageStyles[stage.stage_type] ?? stageStyles.screening}
      {@const isDropTarget = dragOverStageId === stage.id}

      <section
        aria-label={stage.name}
        ondragover={(e) => handleDragOver(e, stage.id)}
        ondragleave={() => {
          if (dragOverStageId === stage.id) dragOverStageId = null;
        }}
        ondrop={(e) => void handleDrop(e, stage.id)}
        class={`flex h-full w-72 shrink-0 flex-col overflow-hidden rounded-lg border transition ${
          isDropTarget
            ? "border-blue bg-base/80 ring-1 ring-blue/40"
            : "border-surface-0 bg-mantle"
        }`}
      >
        <!-- Stage Accent Strip -->
        <div class={`h-0.5 w-full ${style.bar}`}></div>

        <!-- Column Header -->
        <div class="flex items-center justify-between border-b border-surface-0 bg-base px-3 py-2.5">
          <div class="flex items-center gap-2">
            <span class={`h-2 w-2 rounded-full ${style.dot}`}></span>
            <h2 class="text-xs font-semibold text-text">{stage.name}</h2>
          </div>
          <span class="rounded-full bg-surface-0 px-2 py-0.5 text-[11px] font-medium text-subtext-0">
            {stageCards.length}
          </span>
        </div>

        <!-- Cards -->
        <div class="flex flex-1 flex-col gap-2 overflow-y-auto p-2">
          {#if stageCards.length === 0}
            <div class="rounded-md border border-dashed border-surface-0/70 p-4 text-center text-[11px] text-overlay-0">
              Drop candidate here
            </div>
          {:else}
            {#each stageCards as card (card.application_id)}
              {@const selected = ats.selectedCandidateId === card.candidate_profile_id}
              {@const nextId = nextStageId(stage.id)}
              {@const tags = parseTags(card.tags)}

              <div
                role="button"
                tabindex="0"
                draggable="true"
                ondragstart={(e) => handleDragStart(e, card)}
                ondragend={handleDragEnd}
                onclick={() => void ats.selectCandidate(card.candidate_profile_id)}
                onkeydown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    void ats.selectCandidate(card.candidate_profile_id);
                  }
                }}
                class={`cursor-pointer rounded-lg border p-3 transition ${
                  selected
                    ? "border-blue bg-surface-0"
                    : "border-surface-0 bg-base hover:border-surface-1"
                } ${draggingApplicationId === card.application_id ? "opacity-50" : ""}`}
              >
                <div class="flex items-start justify-between gap-2">
                  <div class="min-w-0">
                    <div class="truncate text-sm font-semibold text-rosewater">
                      {card.full_name}
                    </div>
                    <div class="truncate text-xs text-subtext-0">
                      {#if card.current_title && card.current_company}
                        {card.current_title} @ {card.current_company}
                      {:else}
                        {card.current_title ?? card.current_company ?? "Candidate"}
                      {/if}
                    </div>
                  </div>
                  {#if card.rating}
                    <span class="shrink-0 rounded bg-surface-0 px-1.5 py-0.5 text-[11px] font-semibold text-yellow">
                      ★ {card.rating}
                    </span>
                  {/if}
                </div>

                {#if tags.length > 0}
                  <div class="mt-2 flex flex-wrap gap-1">
                    {#each tags as tag}
                      <span class="rounded bg-surface-0 px-1.5 py-0.5 text-[10px] text-blue">
                        {tag}
                      </span>
                    {/each}
                  </div>
                {/if}

                <div class="mt-2.5 flex items-center justify-between border-t border-surface-0/70 pt-2 text-[11px] text-overlay-0">
                  <span>{card.days_in_stage}d in stage</span>
                  {#if nextId !== null}
                    <button
                      type="button"
                      onclick={(e) => {
                        e.stopPropagation();
                        void ats.moveCardToStage(card.application_id, nextId, 0);
                      }}
                      class="cursor-pointer rounded bg-surface-0 px-2 py-0.5 font-medium text-green transition hover:bg-surface-1"
                    >
                      Advance →
                    </button>
                  {/if}
                </div>
              </div>
            {/each}
          {/if}
        </div>
      </section>
    {/each}
  </div>
{/if}
