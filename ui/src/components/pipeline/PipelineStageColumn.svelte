<script lang="ts">
  import { ArrowRight, ChevronDown, ChevronUp, Star, StickyNote } from "@lucide/svelte";
  import type { CandidateBoardCard, PipelineStage, StageType } from "../../lib/api";
  import { parseTags } from "../../lib/format";
  import { ats } from "../../lib/state.svelte";
  import CardNotesPreview from "../CardNotesPreview.svelte";
  import EntityCard from "../EntityCard.svelte";

  interface Props {
    stage: PipelineStage;
    cards: CandidateBoardCard[];
    nextStageId: number | null;
    focusedCandidateId: number | null;
    draggingApplicationId: number | null;
    isDropTarget: boolean;
    dropInsertIndex: number | null;
    hasActiveBoardFilter: boolean;
    expandedNoteCards: Record<number, boolean>;
    onFocusCandidate: (candidateId: number) => void;
    onToggleCardNotes: (applicationId: number) => void;
    onContextMenu: (x: number, y: number, candidateId: number) => void;
    onDragStart: (e: DragEvent, card: CandidateBoardCard) => void;
    onDragEnd: () => void;
    onColumnDragOver: (e: DragEvent, cardCount: number) => void;
    onColumnDragLeave: (e: DragEvent) => void;
    onListDragOver: (e: DragEvent, cardCount: number) => void;
    onCardDragOver: (e: DragEvent, visibleIndex: number) => void;
    onDrop: (e: DragEvent) => void;
  }

  let {
    stage,
    cards,
    nextStageId,
    focusedCandidateId,
    draggingApplicationId,
    isDropTarget,
    dropInsertIndex,
    hasActiveBoardFilter,
    expandedNoteCards,
    onFocusCandidate,
    onToggleCardNotes,
    onContextMenu,
    onDragStart,
    onDragEnd,
    onColumnDragOver,
    onColumnDragLeave,
    onListDragOver,
    onCardDragOver,
    onDrop,
  }: Props = $props();

  const stageStyles: Record<StageType, { bar: string; dot: string }> = {
    applied: { bar: "bg-overlay-0", dot: "bg-overlay-0" },
    screening: { bar: "bg-sky", dot: "bg-sky" },
    interview: { bar: "bg-yellow", dot: "bg-yellow" },
    shortlisted: { bar: "bg-mauve", dot: "bg-mauve" },
    offer: { bar: "bg-peach", dot: "bg-peach" },
    hired: { bar: "bg-green", dot: "bg-green" },
    rejected: { bar: "bg-red", dot: "bg-red" },
  };

  const style = $derived(stageStyles[stage.stage_type] ?? stageStyles.screening);
</script>

<section
  id={`board-stage-${stage.id}`}
  aria-label={stage.name}
  ondragover={(e) => onColumnDragOver(e, cards.length)}
  ondragleave={onColumnDragLeave}
  ondrop={onDrop}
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
    <span class="rounded-full bg-surface-0 px-2 py-0.5 text-[0.6875rem] font-medium text-subtext-0">
      {cards.length}
    </span>
  </div>

  <!-- Cards -->
  <div
    role="list"
    class="flex flex-1 flex-col gap-2 overflow-y-auto p-2"
    ondragover={(e) => onListDragOver(e, cards.length)}
  >
    {#if cards.length === 0}
      <div class="rounded-md border border-dashed border-surface-0/70 p-4 text-center text-[0.6875rem] text-overlay-0">
        {hasActiveBoardFilter ? "No matching candidates" : "Drop candidate here"}
      </div>
    {:else}
      {#each cards as card, idx (card.application_id)}
        {@const selected = focusedCandidateId === card.candidate_profile_id}
        {@const tags = parseTags(card.tags, 3)}
        {@const showLineBefore = isDropTarget && dropInsertIndex === idx}

        {#if showLineBefore}
          <div class="h-0.5 w-full rounded-full bg-blue"></div>
        {/if}

        <EntityCard
          id={`board-card-${card.candidate_profile_id}`}
          {selected}
          dragging={draggingApplicationId === card.application_id}
          draggable={true}
          ondragstart={(e) => onDragStart(e, card)}
          oncontextmenu={(e) => {
            e.preventDefault();
            onContextMenu(e.clientX, e.clientY, card.candidate_profile_id);
          }}
          ondragend={onDragEnd}
          ondragover={(e) => onCardDragOver(e, idx)}
          onclick={() => onFocusCandidate(card.candidate_profile_id)}
          ondblclick={() => void ats.selectCandidate(card.candidate_profile_id)}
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
              <span class="inline-flex shrink-0 items-center gap-0.5 rounded bg-surface-0 px-1.5 py-0.5 text-[0.6875rem] font-semibold text-yellow">
                <Star class="size-3 fill-yellow" />
                <span>{card.rating}</span>
              </span>
            {/if}
          </div>

          {#if tags.length > 0}
            <div class="mt-2 flex flex-wrap gap-1">
              {#each tags as tag}
                <span class="rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] text-blue">
                  {tag}
                </span>
              {/each}
            </div>
          {/if}

          <div class="mt-2.5 flex items-center justify-between border-t border-surface-0/70 pt-2 text-[0.6875rem] text-overlay-0">
            <div class="flex items-center gap-2">
              <span>{card.days_in_stage}d in stage</span>
              {#if card.notes && card.notes.length > 0}
                <button
                  type="button"
                  onclick={(e) => {
                    e.stopPropagation();
                    onToggleCardNotes(card.application_id);
                  }}
                  class="inline-flex cursor-pointer items-center gap-1 rounded bg-surface-0/80 px-1.5 py-0.5 text-[0.625rem] font-medium text-subtext-1 transition hover:bg-surface-1"
                >
                  <StickyNote class="size-2.5 text-blue" />
                  <span>{card.notes.length}</span>
                  {#if expandedNoteCards[card.application_id]}
                    <ChevronUp class="size-2.5" />
                  {:else}
                    <ChevronDown class="size-2.5" />
                  {/if}
                </button>
              {/if}
            </div>
            {#if nextStageId !== null}
              <button
                type="button"
                onclick={(e) => {
                  e.stopPropagation();
                  void ats.moveCardToStage(card.application_id, nextStageId, 0);
                }}
                class="inline-flex cursor-pointer items-center gap-1 rounded bg-surface-0 px-2 py-0.5 font-medium text-green transition hover:bg-surface-1"
              >
                <span>Advance</span>
                <ArrowRight class="size-3" />
              </button>
            {/if}
          </div>
          {#if expandedNoteCards[card.application_id] && card.notes && card.notes.length > 0}
            <div
              class="mt-2 space-y-1.5 border-t border-surface-0/70 pt-2"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => e.stopPropagation()}
              role="presentation"
            >
              <CardNotesPreview
                notes={card.notes}
                applicationId={card.application_id}
                clamp={true}
                onNoteClick={(noteId) => {
                  ats.pendingScrollToNoteId = noteId;
                  void ats.selectCandidate(card.candidate_profile_id);
                }}
              />
            </div>
          {/if}
        </EntityCard>
      {/each}

      {#if isDropTarget && dropInsertIndex !== null && dropInsertIndex >= cards.length}
        <div class="h-0.5 w-full rounded-full bg-blue"></div>
      {/if}
    {/if}
  </div>
</section>
