<script lang="ts">
  import type { CandidateBoardCard } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import ContextMenu from "./ContextMenu.svelte";
  import EditPipelineModal from "./pipeline/EditPipelineModal.svelte";
  import PipelineStageColumn from "./pipeline/PipelineStageColumn.svelte";
  import PipelineToolbar from "./pipeline/PipelineToolbar.svelte";

  let draggingApplicationId = $state<number | null>(null);
  let expandedNoteCards = $state<Record<number, boolean>>({});
  let focusedCandidateId = $state<number | null>(null);
  let dragOverStageId = $state<number | null>(null);
  let dropInsertIndex = $state<number | null>(null);

  let boardFilterOverride = $state<string | null>(null);
  let minRatingFilter = $state<number>(0);
  let hideRejectedStage = $state<boolean>(false);

  let showEditPipeline = $state(false);
  let candidateContextMenu = $state<{ x: number; y: number; candidateId: number } | null>(null);

  const activeJob = $derived(ats.jobs.find((j) => j.id === ats.selectedJobId) ?? null);

  function toggleCardNotes(applicationId: number) {
    expandedNoteCards = {
      ...expandedNoteCards,
      [applicationId]: !expandedNoteCards[applicationId],
    };
  }

  $effect(() => {
    const targetId = ats.pendingFocusCandidateId;
    if (
      targetId !== null &&
      ats.boardCards.some((c) => c.candidate_profile_id === targetId)
    ) {
      ats.pendingFocusCandidateId = null;
      focusedCandidateId = targetId;
      requestAnimationFrame(() => {
        document.getElementById(`board-card-${targetId}`)?.scrollIntoView({
          behavior: "smooth",
          block: "center",
          inline: "center",
        });
      });
    }
  });

  $effect(() => {
    const targetStageId = ats.pendingFocusStageId;
    if (
      targetStageId !== null &&
      visibleStages.some((s) => s.id === targetStageId)
    ) {
      ats.pendingFocusStageId = null;
      requestAnimationFrame(() => {
        document.getElementById(`board-stage-${targetStageId}`)?.scrollIntoView({
          behavior: "smooth",
          block: "nearest",
          inline: "center",
        });
      });
    }
  });

  $effect(() => {
    if (activeJob && ats.pendingEditPipelineJobId === activeJob.id) {
      ats.pendingEditPipelineJobId = null;
      showEditPipeline = true;
    }
  });

  const effectiveBoardFilter = $derived(
    boardFilterOverride !== null ? boardFilterOverride : ats.searchQuery
  );

  const ftsMatchedCandidateIds = $derived.by(() => {
    if (!ats.searchQuery.trim() || boardFilterOverride !== null) {
      return null;
    }
    return new Set(ats.talentPool.map((c) => c.id));
  });

  const visibleStages = $derived(
    hideRejectedStage
      ? ats.stages.filter((s) => s.stage_type !== "rejected")
      : ats.stages
  );

  function matchesBoardFilters(card: CandidateBoardCard): boolean {
    if (minRatingFilter > 0 && (card.rating ?? 0) < minRatingFilter) {
      return false;
    }

    const q = effectiveBoardFilter.trim().toLowerCase();
    if (!q) return true;

    if (ftsMatchedCandidateIds && ftsMatchedCandidateIds.has(card.candidate_profile_id)) {
      return true;
    }

    const hay = [
      card.full_name,
      card.email ?? "",
      card.current_title ?? "",
      card.current_company ?? "",
      card.tags ?? "",
    ]
      .join(" ")
      .toLowerCase();

    return q.split(/\s+/).every((term) => hay.includes(term));
  }

  function rawCardsForStage(stageId: number): CandidateBoardCard[] {
    return ats.boardCards.filter((c) => c.stage_id === stageId);
  }

  function cardsForStage(stageId: number): CandidateBoardCard[] {
    return ats.boardCards.filter(
      (c) => c.stage_id === stageId && matchesBoardFilters(c)
    );
  }

  const totalVisibleCards = $derived(
    visibleStages.reduce((acc, s) => acc + cardsForStage(s.id).length, 0)
  );
  const hasActiveBoardFilter = $derived(
    effectiveBoardFilter.trim().length > 0 || minRatingFilter > 0 || hideRejectedStage
  );

  function clearBoardFilters() {
    boardFilterOverride = null;
    if (ats.searchQuery.trim()) {
      ats.searchQuery = "";
      void ats.refreshTalentPool();
    }
    minRatingFilter = 0;
    hideRejectedStage = false;
  }

  function nextStageId(currentStageId: number): number | null {
    const idx = ats.stages.findIndex((s) => s.id === currentStageId);
    if (idx >= 0 && idx + 1 < ats.stages.length) {
      return ats.stages[idx + 1].id;
    }
    return null;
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
    dropInsertIndex = null;
  }

  function handleColumnDragOver(e: DragEvent, stageId: number, cardCount: number) {
    if (draggingApplicationId === null) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    dragOverStageId = stageId;
    if (dropInsertIndex === null) {
      dropInsertIndex = cardCount;
    }
  }

  function handleCardDragOver(e: DragEvent, stageId: number, visibleIndex: number) {
    if (draggingApplicationId === null) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const isAfterMidpoint = e.clientY > rect.top + rect.height / 2;
    dragOverStageId = stageId;
    dropInsertIndex = isAfterMidpoint ? visibleIndex + 1 : visibleIndex;
  }

  async function handleDrop(e: DragEvent, targetStageId: number) {
    e.preventDefault();
    const raw = e.dataTransfer?.getData("text/plain");
    const appId = draggingApplicationId ?? (raw ? Number(raw) : null);
    const chosenVisibleIdx = dropInsertIndex;
    draggingApplicationId = null;
    dragOverStageId = null;
    dropInsertIndex = null;
    if (!appId) return;

    const existing = ats.boardCards.find((c) => c.application_id === appId);
    const stageCards = rawCardsForStage(targetStageId);
    const visibleCards = cardsForStage(targetStageId);

    let targetPos: number;
    if (chosenVisibleIdx === null || chosenVisibleIdx >= visibleCards.length) {
      targetPos = stageCards.length;
    } else {
      const anchorCard = visibleCards[chosenVisibleIdx];
      const rawIdx = stageCards.findIndex(
        (c) => c.application_id === anchorCard.application_id
      );
      targetPos = rawIdx >= 0 ? rawIdx : stageCards.length;
    }

    if (existing && existing.stage_id === targetStageId) {
      const fromIdx = stageCards.findIndex((c) => c.application_id === appId);
      if (fromIdx >= 0 && targetPos > fromIdx) {
        targetPos -= 1;
      }
      if (fromIdx === targetPos) return;
    }

    await ats.moveCardToStage(appId, targetStageId, Math.max(0, targetPos));
  }
</script>

<div class="flex h-full flex-1 flex-col overflow-hidden">
  <PipelineToolbar
    {effectiveBoardFilter}
    {minRatingFilter}
    {hideRejectedStage}
    {hasActiveBoardFilter}
    {totalVisibleCards}
    onFilterChange={(v) => (boardFilterOverride = v)}
    onMinRatingChange={(v) => (minRatingFilter = v)}
    onToggleHideRejected={(checked) => (hideRejectedStage = checked)}
    onClearFilters={clearBoardFilters}
    onOpenEditPipeline={() => {
      if (activeJob) showEditPipeline = true;
    }}
  />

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
    <div class="flex flex-1 gap-3.5 overflow-x-auto p-4">
      {#each visibleStages as stage (stage.id)}
        {@const stageCards = cardsForStage(stage.id)}
        <PipelineStageColumn
          {stage}
          cards={stageCards}
          nextStageId={nextStageId(stage.id)}
          {focusedCandidateId}
          {draggingApplicationId}
          isDropTarget={dragOverStageId === stage.id}
          {dropInsertIndex}
          {hasActiveBoardFilter}
          {expandedNoteCards}
          onFocusCandidate={(id) => (focusedCandidateId = id)}
          onToggleCardNotes={toggleCardNotes}
          onContextMenu={(x, y, candidateId) => (candidateContextMenu = { x, y, candidateId })}
          onDragStart={handleDragStart}
          onDragEnd={handleDragEnd}
          onColumnDragOver={(e, count) => handleColumnDragOver(e, stage.id, count)}
          onColumnDragLeave={(e) => {
            if (
              dragOverStageId === stage.id &&
              !(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node)
            ) {
              dragOverStageId = null;
              dropInsertIndex = null;
            }
          }}
          onListDragOver={(e, count) => {
            if (e.target === e.currentTarget) {
              dragOverStageId = stage.id;
              dropInsertIndex = count;
            }
          }}
          onCardDragOver={(e, idx) => handleCardDragOver(e, stage.id, idx)}
          onDrop={(e) => void handleDrop(e, stage.id)}
        />
      {/each}
    </div>
  {/if}
</div>

{#if showEditPipeline && activeJob}
  <EditPipelineModal job={activeJob} onClose={() => (showEditPipeline = false)} />
{/if}

{#if candidateContextMenu}
  {@const menu = candidateContextMenu}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    items={[
      {
        label: "Edit Candidate",
        icon: "edit",
        onClick: () => {
          void ats.openCandidateEditModal(menu.candidateId);
        },
      },
      {
        label: "Add Note",
        icon: "note",
        onClick: () => {
          void ats.openCandidateTab(menu.candidateId, { focus: true, expand: true, focusNote: true });
        },
      },
      {
        label: "Delete Candidate",
        icon: "delete",
        danger: true,
        onClick: () => {
          void ats.deleteCandidate(menu.candidateId);
        },
      },
    ]}
    onClose={() => (candidateContextMenu = null)}
  />
{/if}
