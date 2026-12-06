<script lang="ts">
  import { ArrowRight, ChevronDown, ChevronUp, Pin, Search, SlidersHorizontal, Star, StickyNote, X } from "@lucide/svelte";
  import { api, type CandidateBoardCard, type StageType } from "../lib/api";
  import { parseTags } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import ContextMenu from "./ContextMenu.svelte";
  import PipelineStageEditor, { type EditableStage } from "./PipelineStageEditor.svelte";

  let draggingApplicationId = $state<number | null>(null);
  let expandedNoteCards = $state<Record<number, boolean>>({});

  function toggleCardNotes(applicationId: number) {
    expandedNoteCards = {
      ...expandedNoteCards,
      [applicationId]: !expandedNoteCards[applicationId],
    };
  }
  let focusedCandidateId = $state<number | null>(null);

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
  let dragOverStageId = $state<number | null>(null);
  let dropInsertIndex = $state<number | null>(null);

  // Board filtering state
  let boardFilterOverride = $state<string | null>(null);
  let minRatingFilter = $state<number>(0);
  let hideRejectedStage = $state<boolean>(false);

  // Edit pipeline modal state
  let showEditPipeline = $state(false);
  let candidateContextMenu = $state<{ x: number; y: number; candidateId: number } | null>(null);
  let editStages = $state<EditableStage[]>([]);
  let saveAsClientDefault = $state(false);
  let savingPipeline = $state(false);
  let deleteMigrations = $state<{ stage_id: number; move_to_stage_id: number }[]>([]);
  let pendingDeleteStage = $state<{
    stage: EditableStage;
    index: number;
    moveToStageId: number;
  } | null>(null);

  const activeJob = $derived(ats.jobs.find((j) => j.id === ats.selectedJobId) ?? null);

  function openEditPipeline() {
    if (!activeJob) return;
    const cardCounts = new Map<number, number>();
    for (const card of ats.boardCards) {
      cardCounts.set(card.stage_id, (cardCounts.get(card.stage_id) ?? 0) + 1);
    }
    editStages = ats.stages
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
    if (!activeJob) return;
    const appliedStage = ats.stages.find((s) => s.stage_type === "applied");
    const prevStage = index > 0 ? editStages[index - 1] : null;
    const defaultTargetId = (prevStage?.id ?? appliedStage?.id ?? ats.stages[0]?.id) || 0;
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
    if (!activeJob) return;
    savingPipeline = true;
    try {
      await api.updateJobPipeline(activeJob.id, {
        stages: editStages.map((s) => ({
          id: s.id ?? null,
          name: s.name.trim() || s.stage_type,
          stage_type: s.stage_type,
        })),
        delete_stage_migrations: deleteMigrations,
        save_as_client_default: saveAsClientDefault,
      });
      await ats.selectJob(activeJob.id);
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

  $effect(() => {
    if (activeJob && ats.pendingEditPipelineJobId === activeJob.id) {
      ats.pendingEditPipelineJobId = null;
      openEditPipeline();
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

  const stageStyles: Record<StageType, { bar: string; dot: string }> = {
    applied: { bar: "bg-overlay-0", dot: "bg-overlay-0" },
    screening: { bar: "bg-sky", dot: "bg-sky" },
    interview: { bar: "bg-yellow", dot: "bg-yellow" },
    shortlisted: { bar: "bg-mauve", dot: "bg-mauve" },
    offer: { bar: "bg-peach", dot: "bg-peach" },
    hired: { bar: "bg-green", dot: "bg-green" },
    rejected: { bar: "bg-red", dot: "bg-red" },
  };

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

    // Map visible insertion index to raw stage index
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
  <!-- Client / Job Pickers (left) & Board Search / Filters (right) -->
  <div class="flex flex-wrap items-center justify-between gap-2.5 border-b border-surface-0 bg-mantle/80 px-4 py-2 text-xs">
    <!-- Client & Job Pickers -->
    <div class="flex flex-wrap items-center gap-1.5">
      <select
        aria-label="Client"
        class="max-w-44 cursor-pointer rounded-md border border-surface-1 bg-base px-2.5 py-1 text-xs font-semibold text-blue outline-none focus:border-blue"
        value={ats.selectedClientId === null ? "" : String(ats.selectedClientId)}
        onchange={(e) => {
          const val = (e.currentTarget as HTMLSelectElement).value;
          void ats.selectClient(val === "" ? null : Number(val));
        }}
      >
        <option value="" class="bg-base text-text">All Clients</option>
        {#each ats.clients as client (client.id)}
          <option value={String(client.id)} class="bg-base text-text">
            {client.name}
          </option>
        {/each}
      </select>

      <select
        aria-label="Job"
        class="max-w-56 cursor-pointer rounded-md border border-surface-1 bg-base px-2.5 py-1 text-xs font-semibold text-green outline-none focus:border-blue disabled:opacity-60"
        value={ats.selectedJobId === null ? "" : String(ats.selectedJobId)}
        disabled={ats.jobs.length === 0}
        onchange={(e) => {
          const val = (e.currentTarget as HTMLSelectElement).value;
          if (val) void ats.selectJob(Number(val));
        }}
      >
        {#if ats.jobs.length === 0}
          <option value="" class="bg-base text-overlay-0">No Active Jobs</option>
        {:else}
          {#each ats.jobs as job (job.id)}
            {@const client =
              ats.selectedClientId === null
                ? ats.clients.find((c) => c.id === job.client_id)
                : null}
            <option value={String(job.id)} class="bg-base text-text">
              {client ? `${client.name} — ${job.title}` : job.title}
            </option>
          {/each}
        {/if}
      </select>
    </div>

    <!-- Search, Ratings & Hide Rejected (center) -->
    <div class="ml-auto flex flex-wrap items-center justify-center gap-2">
      <div class="relative flex items-center">
        <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
        <input
          type="text"
          value={effectiveBoardFilter}
          oninput={(e) => {
            boardFilterOverride = (e.currentTarget as HTMLInputElement).value;
          }}
          placeholder="Filter board cards (name, skill, title)..."
          class="w-64 rounded-md border border-surface-1 bg-base py-1 pl-8 pr-6 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        {#if effectiveBoardFilter.trim()}
          <button
            type="button"
            onclick={() => (boardFilterOverride = "")}
            class="absolute right-1.5 cursor-pointer text-overlay-0 hover:text-text"
            aria-label="Clear board filter"
          >
            <X class="size-3.5" />
          </button>
        {/if}
      </div>

      <select
        bind:value={minRatingFilter}
        class="cursor-pointer rounded-md border border-surface-1 bg-base px-2.5 py-1 text-xs text-text focus:border-blue focus:outline-none"
      >
        <option value={0}>All Ratings</option>
        <option value={3}>★ 3+ Stars</option>
        <option value={4}>★ 4+ Stars</option>
        <option value={5}>★ 5 Stars</option>
      </select>

      <label class="flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-0 bg-base px-2.5 py-1 text-subtext-1 hover:border-surface-1">
        <input type="checkbox" bind:checked={hideRejectedStage} />
        Hide Rejected
      </label>

      {#if hasActiveBoardFilter}
        <button
          type="button"
          onclick={clearBoardFilters}
          class="cursor-pointer rounded bg-surface-0 px-2 py-1 text-[0.6875rem] font-medium text-blue hover:bg-surface-1"
        >
          Reset Filters
        </button>
      {/if}

      <button
        type="button"
        onclick={openEditPipeline}
        class="ml-auto flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-0 bg-base px-2.5 py-1 text-subtext-1 hover:border-surface-1 hover:text-text"
      >
        <SlidersHorizontal class="h-3.5 w-3.5" />
        Edit Pipeline
      </button>
    </div>

    <!-- Active Card Count (right) -->
    <div class="ml-auto flex justify-end text-right text-[0.6875rem] text-overlay-0">
      {totalVisibleCards} of {ats.boardCards.length} active card{ats.boardCards.length === 1 ? "" : "s"}
    </div>
  </div>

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
    <!-- Columns -->
    <div class="flex flex-1 gap-3.5 overflow-x-auto p-4">
      {#each visibleStages as stage (stage.id)}
        {@const stageCards = cardsForStage(stage.id)}
        {@const style = stageStyles[stage.stage_type] ?? stageStyles.screening}
        {@const isDropTarget = dragOverStageId === stage.id}

        <section
          id={`board-stage-${stage.id}`}
          aria-label={stage.name}
          ondragover={(e) => handleColumnDragOver(e, stage.id, stageCards.length)}
          ondragleave={(e) => {
            if (
              dragOverStageId === stage.id &&
              !(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node)
            ) {
              dragOverStageId = null;
              dropInsertIndex = null;
            }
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
            <span class="rounded-full bg-surface-0 px-2 py-0.5 text-[0.6875rem] font-medium text-subtext-0">
              {stageCards.length}
            </span>
          </div>

          <!-- Cards -->
          <div
            role="list"
            class="flex flex-1 flex-col gap-2 overflow-y-auto p-2"
            ondragover={(e) => {
              if (e.target === e.currentTarget) {
                dragOverStageId = stage.id;
                dropInsertIndex = stageCards.length;
              }
            }}
          >
            {#if stageCards.length === 0}
              <div class="rounded-md border border-dashed border-surface-0/70 p-4 text-center text-[0.6875rem] text-overlay-0">
                {hasActiveBoardFilter ? "No matching candidates" : "Drop candidate here"}
              </div>
            {:else}
              {#each stageCards as card, idx (card.application_id)}
                {@const selected = focusedCandidateId === card.candidate_profile_id}
                {@const nextId = nextStageId(stage.id)}
                {@const tags = parseTags(card.tags, 3)}
                {@const showLineBefore = isDropTarget && dropInsertIndex === idx}

                {#if showLineBefore}
                  <div class="h-0.5 w-full rounded-full bg-blue"></div>
                {/if}

                <div
                  id={`board-card-${card.candidate_profile_id}`}
                  role="button"
                  tabindex="0"
                  draggable="true"
                  ondragstart={(e) => handleDragStart(e, card)}
                  oncontextmenu={(e) => {
                    e.preventDefault();
                    candidateContextMenu = {
                      x: e.clientX,
                      y: e.clientY,
                      candidateId: card.candidate_profile_id,
                    };
                  }}
                  ondragend={handleDragEnd}
                  ondragover={(e) => handleCardDragOver(e, stage.id, idx)}
                  onclick={() => (focusedCandidateId = card.candidate_profile_id)}
                  ondblclick={() => void ats.selectCandidate(card.candidate_profile_id)}
                  onkeydown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      void ats.selectCandidate(card.candidate_profile_id);
                    }
                  }}
                  class={`cursor-pointer rounded-lg border p-3 transition ${
                    selected
                      ? "border-blue bg-blue/10"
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
                            toggleCardNotes(card.application_id);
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
                    {#if nextId !== null}
                      <button
                        type="button"
                        onclick={(e) => {
                          e.stopPropagation();
                          void ats.moveCardToStage(card.application_id, nextId, 0);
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
                      {#each card.notes as note (note.id)}
                        <button
                          type="button"
                          onclick={() => {
                            ats.pendingScrollToNoteId = note.id;
                            void ats.selectCandidate(card.candidate_profile_id);
                          }}
                          class={`block w-full cursor-pointer rounded border px-2 py-1.5 text-left text-[0.6875rem] transition hover:border-blue/50 ${note.pinned ? "border-amber/40 bg-amber/5" : "border-surface-0 bg-mantle/60"}`}
                        >
                          <div class="mb-0.5 flex items-center gap-1.5">
                            {#if note.pinned}
                              <span class="inline-flex items-center gap-0.5 text-[0.625rem] font-semibold text-amber">
                                <Pin class="size-2.5" />
                                <span>Pinned</span>
                              </span>
                            {/if}
                            {#if note.job_application_id === card.application_id}
                              <span class="rounded bg-blue/12 px-1 py-0.2 text-[0.625rem] font-medium text-blue">
                                This job
                              </span>
                            {/if}
                          </div>
                          <p class="line-clamp-3 whitespace-pre-wrap text-subtext-1">{note.content}</p>
                        </button>
                      {/each}
                    </div>
                  {/if}
                </div>
              {/each}

              {#if isDropTarget && dropInsertIndex !== null && dropInsertIndex >= stageCards.length}
                <div class="h-0.5 w-full rounded-full bg-blue"></div>
              {/if}
            {/if}
          </div>
        </section>
      {/each}
    </div>
  {/if}
</div>

{#if showEditPipeline && activeJob}
  {@const boardClient = ats.clients.find((c) => c.id === activeJob.client_id)}
  <div class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4">
    <div class="w-full max-w-lg rounded-lg border border-surface-1 bg-base p-5 shadow-xl">
      <div class="mb-4 flex items-center justify-between">
        <div>
          <h3 class="text-sm font-semibold text-text">Edit Pipeline Stages</h3>
          <p class="text-xs text-subtext-0">{activeJob.title}</p>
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
              {#each ats.stages.filter((s) => s.id !== pendingDeleteStage?.stage.id) as s}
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
          void ats.openCandidateTab(menu.candidateId, { focus: true, edit: true });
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
