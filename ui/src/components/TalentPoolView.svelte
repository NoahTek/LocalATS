<script lang="ts">
  import { onDestroy } from "svelte";
  import type { CandidateProfile } from "../lib/api";
  import { exportCandidatesCsv } from "../lib/csv-export";
  import { parseTags } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import ContextMenu from "./ContextMenu.svelte";
  import TalentBulkActionBar from "./TalentBulkActionBar.svelte";
  import TalentBulkEditModal from "./TalentBulkEditModal.svelte";
  import TalentPoolRow from "./talent/TalentPoolRow.svelte";
  import TalentPoolToolbar from "./talent/TalentPoolToolbar.svelte";

  const availableSources = $derived.by(() => {
    const map = new Map<string, string>(ats.sources.map((s) => [s.key, s.label]));
    for (const c of ats.talentPool) {
      if (c.source && !map.has(c.source)) {
        map.set(c.source, c.source);
      }
    }
    return Array.from(map.entries()).map(([value, label]) => ({ value, label }));
  });

  let selectedIds = $state<Set<number>>(new Set());
  let tagFilter = $state<string | null>(null);
  let talentSearchTimer: ReturnType<typeof setTimeout> | null = null;
  let lastAnchorId = $state<number | null>(null);
  let focusedCandidateId = $state<number | null>(null);
  let confirmBulkDelete = $state(false);
  let bulkBusy = $state(false);
  let candidateContextMenu = $state<{ x: number; y: number; candidateId: number } | null>(null);
  let showBulkEditModal = $state(false);

  function handleTalentSearchInput(value: string) {
    ats.searchQuery = value;
    if (talentSearchTimer) clearTimeout(talentSearchTimer);
    talentSearchTimer = setTimeout(() => {
      void ats.refreshTalentPool();
    }, 180);
  }

  function clearTalentSearch() {
    if (talentSearchTimer) clearTimeout(talentSearchTimer);
    ats.searchQuery = "";
    void ats.refreshTalentPool();
  }

  onDestroy(() => {
    if (talentSearchTimer) clearTimeout(talentSearchTimer);
  });

  const displayedCandidates = $derived(
    tagFilter
      ? ats.talentPool.filter((c) =>
          parseTags(c.tags).some((t) => t.toLowerCase() === tagFilter!.toLowerCase())
        )
      : ats.talentPool
  );

  const visibleIds = $derived(displayedCandidates.map((c) => c.id));
  const selectionActive = $derived(selectedIds.size > 0);
  const selectedVisibleCount = $derived(
    visibleIds.filter((id) => selectedIds.has(id)).length
  );
  const allVisibleSelected = $derived(
    visibleIds.length > 0 && selectedVisibleCount === visibleIds.length
  );
  const someVisibleSelected = $derived(
    selectedVisibleCount > 0 && selectedVisibleCount < visibleIds.length
  );

  $effect(() => {
    const visibleSet = new Set(visibleIds);
    const next = new Set<number>();
    let changed = false;
    for (const id of selectedIds) {
      if (visibleSet.has(id)) {
        next.add(id);
      } else {
        changed = true;
      }
    }
    if (changed) {
      selectedIds = next;
      confirmBulkDelete = false;
    }
  });

  function toggleOne(id: number) {
    const next = new Set(selectedIds);
    if (next.has(id)) {
      next.delete(id);
    } else {
      next.add(id);
    }
    selectedIds = next;
    lastAnchorId = id;
    confirmBulkDelete = false;
  }

  function selectRange(targetId: number, additive: boolean) {
    const anchorIdx = lastAnchorId !== null ? visibleIds.indexOf(lastAnchorId) : -1;
    const targetIdx = visibleIds.indexOf(targetId);
    if (anchorIdx === -1 || targetIdx === -1) {
      toggleOne(targetId);
      return;
    }
    const [start, end] = anchorIdx <= targetIdx ? [anchorIdx, targetIdx] : [targetIdx, anchorIdx];
    const next = additive ? new Set(selectedIds) : new Set<number>();
    for (let i = start; i <= end; i++) {
      next.add(visibleIds[i]);
    }
    selectedIds = next;
    confirmBulkDelete = false;
  }

  function handleRowClick(e: MouseEvent, candidateId: number) {
    if (e.shiftKey) {
      e.preventDefault();
      selectRange(candidateId, e.ctrlKey || e.metaKey);
      return;
    }
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault();
      toggleOne(candidateId);
      return;
    }
    lastAnchorId = candidateId;
    focusedCandidateId = candidateId;
  }

  function toggleAllVisible() {
    selectedIds = allVisibleSelected ? new Set() : new Set(visibleIds);
    confirmBulkDelete = false;
  }

  function clearSelection() {
    selectedIds = new Set();
    confirmBulkDelete = false;
  }

  async function executeBulkDelete() {
    bulkBusy = true;
    try {
      await ats.bulkDeleteCandidates(Array.from(selectedIds));
      clearSelection();
    } finally {
      bulkBusy = false;
    }
  }

  async function executeBulkArchiveToggle() {
    bulkBusy = true;
    try {
      const nextStatus = ats.talentStatusFilter === "archived" ? "active" : "archived";
      await ats.bulkSetCandidateStatus(Array.from(selectedIds), nextStatus);
      clearSelection();
    } finally {
      bulkBusy = false;
    }
  }

  function toggleArchivedTalent() {
    clearSelection();
    void ats.setTalentStatusFilter(ats.talentStatusFilter === "archived" ? "active" : "archived");
  }

  async function exportSelectedCsv() {
    const selected = ats.talentPool.filter((c) => selectedIds.has(c.id));
    await exportCandidatesCsv(selected, (msg) => ats.showNotice("success", msg));
  }

  function fullName(c: CandidateProfile): string {
    return `${c.first_name} ${c.last_name}`.trim();
  }
</script>

<div class="flex h-full flex-1 flex-col gap-4 overflow-hidden p-5">
  <TalentPoolToolbar
    {tagFilter}
    {availableSources}
    displayedCount={displayedCandidates.length}
    onSearchInput={handleTalentSearchInput}
    onClearSearch={clearTalentSearch}
    onTagFilterChange={(v) => (tagFilter = v)}
    onToggleArchived={toggleArchivedTalent}
  />

  {#if selectedIds.size > 0}
    <TalentBulkActionBar
      selectedCount={selectedIds.size}
      visibleCount={visibleIds.length}
      {allVisibleSelected}
      showingArchived={ats.talentStatusFilter === "archived"}
      {bulkBusy}
      {confirmBulkDelete}
      onSelectAll={toggleAllVisible}
      onClear={clearSelection}
      onSubmitSelected={() => {
        const ids = Array.from(selectedIds);
        if (ids.length === 0) return;
        ats.submitModal = {
          candidateId: ids[0],
          candidateIds: ids,
          candidateName: `${ids.length} selected candidate${ids.length === 1 ? "" : "s"}`,
        };
      }}
      onOpenBulkEdit={() => (showBulkEditModal = true)}
      onExportCsv={() => void exportSelectedCsv()}
      onToggleArchiveSelected={() => void executeBulkArchiveToggle()}
      onRequestDelete={() => (confirmBulkDelete = true)}
      onCancelDelete={() => (confirmBulkDelete = false)}
      onConfirmDelete={() => void executeBulkDelete()}
    />
  {/if}

  <!-- Table -->
  <div class="flex-1 overflow-auto rounded-lg border border-surface-0 bg-mantle">
    <div class="sticky top-0 z-10 grid min-w-[980px] grid-cols-[36px_minmax(190px,1.25fr)_minmax(160px,1fr)_64px_minmax(125px,0.85fr)_minmax(140px,0.9fr)_minmax(160px,1.1fr)_105px] items-center border-b border-surface-0 bg-base px-4 py-2.5 text-[0.6875rem] font-semibold tracking-wider text-subtext-0 uppercase">
      <div class="flex items-center">
        <input
          type="checkbox"
          checked={allVisibleSelected}
          indeterminate={someVisibleSelected}
          onchange={toggleAllVisible}
          aria-label="Select all visible candidates"
          class={`size-3.5 cursor-pointer accent-blue transition-opacity ${
            selectionActive ? "opacity-100" : "opacity-0 hover:opacity-100 focus:opacity-100"
          }`}
        />
      </div>
      <div>Candidate</div>
      <div>Contact</div>
      <div>Exp</div>
      <div>Location</div>
      <div>Education</div>
      <div>Skills & Tags</div>
      <div>Source</div>
    </div>

    <div class="min-w-[980px]">
      {#if displayedCandidates.length === 0}
        <div class="p-8 text-center text-sm text-overlay-0">
          No candidates match your current search or filter.
        </div>
      {:else}
        {#each displayedCandidates as candidate (candidate.id)}
          <TalentPoolRow
            {candidate}
            selected={focusedCandidateId === candidate.id}
            checked={selectedIds.has(candidate.id)}
            {selectionActive}
            onRowClick={(e) => handleRowClick(e, candidate.id)}
            onDoubleClick={() => void ats.selectCandidate(candidate.id)}
            onContextMenu={(e) => {
              e.preventDefault();
              candidateContextMenu = {
                x: e.clientX,
                y: e.clientY,
                candidateId: candidate.id,
              };
            }}
            onCheckboxClick={(e) => {
              e.stopPropagation();
              if (e.shiftKey) {
                e.preventDefault();
                selectRange(candidate.id, true);
              }
            }}
            onCheckboxToggle={() => toggleOne(candidate.id)}
          />
        {/each}
      {/if}
    </div>
  </div>
</div>

{#if showBulkEditModal}
  <TalentBulkEditModal
    selectedIds={Array.from(selectedIds)}
    {bulkBusy}
    onSetBusy={(busy) => (bulkBusy = busy)}
    onClose={() => (showBulkEditModal = false)}
    onApplied={() => {
      showBulkEditModal = false;
      clearSelection();
    }}
  />
{/if}

{#if candidateContextMenu}
  {@const menu = candidateContextMenu}
  {@const isBulkContext = selectedIds.size > 1 && selectedIds.has(menu.candidateId)}
  {@const bulkIds = isBulkContext ? Array.from(selectedIds) : []}
  {@const targetCandidate = ats.talentPool.find((c) => c.id === menu.candidateId)}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    items={isBulkContext
      ? [
          {
            label: `Submit ${bulkIds.length} Candidates to Job`,
            icon: "submit",
            onClick: () => {
              ats.submitModal = {
                candidateId: bulkIds[0],
                candidateIds: bulkIds,
                candidateName: `${bulkIds.length} selected candidates`,
              };
            },
          },
          {
            label: `Bulk Edit ${bulkIds.length} Candidates`,
            icon: "edit",
            onClick: () => {
              showBulkEditModal = true;
            },
          },
          {
            label: `Export ${bulkIds.length} Candidates (CSV)`,
            icon: "note",
            onClick: () => {
              void exportSelectedCsv();
            },
          },
          {
            label:
              ats.talentStatusFilter === "archived"
                ? `Unarchive ${bulkIds.length} Candidates`
                : `Archive ${bulkIds.length} Candidates`,
            icon: "archive",
            onClick: () => {
              void executeBulkArchiveToggle();
            },
          },
          {
            label: `Delete ${bulkIds.length} Candidates`,
            icon: "delete",
            danger: true,
            onClick: () => {
              confirmBulkDelete = true;
            },
          },
        ]
      : [
          {
            label: "Edit Candidate",
            icon: "edit",
            onClick: () => {
              void ats.openCandidateEditModal(menu.candidateId);
            },
          },
          {
            label: "Submit to Job",
            icon: "submit",
            onClick: () => {
              ats.submitModal = {
                candidateId: menu.candidateId,
                candidateName: targetCandidate ? fullName(targetCandidate) : "Candidate",
              };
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
            label:
              targetCandidate?.status === "archived" || ats.talentStatusFilter === "archived"
                ? "Unarchive Candidate"
                : "Archive Candidate",
            icon: "archive",
            onClick: () => {
              const next =
                targetCandidate?.status === "archived" || ats.talentStatusFilter === "archived"
                  ? "active"
                  : "archived";
              void ats.setCandidateStatus(menu.candidateId, next);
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
