<script lang="ts">
  import { BriefcaseBusiness, FileUp, Mail, Phone, Search, UserPlus, X } from "@lucide/svelte";
  import type { CandidateProfile, EducationEntry } from "../lib/api";
  import { exportCandidatesCsv } from "../lib/csv-export";
  import { formatDate, parseTags } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import ContextMenu from "./ContextMenu.svelte";
  import Select from "./Select.svelte";
  import TalentBulkActionBar from "./TalentBulkActionBar.svelte";
  import TalentBulkEditModal from "./TalentBulkEditModal.svelte";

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
  let lastAnchorId = $state<number | null>(null);
  let focusedCandidateId = $state<number | null>(null);
  let confirmBulkDelete = $state(false);
  let bulkBusy = $state(false);
  let candidateContextMenu = $state<{ x: number; y: number; candidateId: number } | null>(null);

  let showBulkEditModal = $state(false);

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

  // Prune any selected IDs that are no longer in the current talentPool list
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
    if (allVisibleSelected) {
      selectedIds = new Set();
    } else {
      selectedIds = new Set(visibleIds);
    }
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

  async function exportSelectedCsv() {
    const selected = ats.talentPool.filter((c) => selectedIds.has(c.id));
    await exportCandidatesCsv(selected, (msg) => ats.showNotice("success", msg));
  }

  function sourceBadgeClass(source: string): string {
    switch (source) {
      case "naukri":
        return "border-sky/60 bg-sky/10 text-sky";
      case "direct":
        return "border-green/60 bg-green/10 text-green";
      case "bulk_sourcing":
        return "border-mauve/60 bg-mauve/10 text-mauve";
      case "resume_ingestion":
        return "border-peach/60 bg-peach/10 text-peach";
      default:
        return "border-surface-1 bg-surface-0 text-text";
    }
  }

  function fullName(c: CandidateProfile): string {
    return `${c.first_name} ${c.last_name}`.trim();
  }

  function parseTopEducations(c: CandidateProfile): string[] {
    if (c.educations_json) {
      try {
        const parsed = JSON.parse(c.educations_json) as EducationEntry[];
        if (Array.isArray(parsed) && parsed.length > 0) {
          return parsed.slice(0, 2).map((e) => e.canonical).filter(Boolean);
        }
      } catch {
        // ignore invalid json
      }
    }
    return c.highest_education ? [c.highest_education] : [];
  }

  function headline(c: CandidateProfile): string {
    if (c.current_title && c.current_company) return `${c.current_title} @ ${c.current_company}`;
    return c.current_title ?? c.current_company ?? "Available";
  }

  function splitSnippet(snippet: string): { text: string; match: boolean }[] {
    const parts: { text: string; match: boolean }[] = [];
    const regex = /\[\[(.*?)\]\]/g;
    let lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = regex.exec(snippet)) !== null) {
      if (m.index > lastIndex) {
        parts.push({ text: snippet.slice(lastIndex, m.index), match: false });
      }
      parts.push({ text: m[1], match: true });
      lastIndex = regex.lastIndex;
    }
    if (lastIndex < snippet.length) {
      parts.push({ text: snippet.slice(lastIndex), match: false });
    }
    return parts;
  }
</script>

<div class="flex h-full flex-1 flex-col gap-4 overflow-hidden p-5">
  <!-- Bench Header -->
  <div class="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-surface-0 bg-mantle p-4">
    <div>
      <h1 class="text-base font-bold text-text">Global Talent Pool Bench</h1>
      <p class="mt-0.5 text-xs text-subtext-0">
        Manage your agency candidate bench, bulk-ingest PDF resumes, and submit candidates across client requisitions.
      </p>
    </div>

    <div class="flex items-center gap-2">
      <label class="flex cursor-pointer items-center gap-1.5 text-xs text-subtext-0">
        <input type="checkbox" bind:checked={ats.skipReviewOnMultiIngest} />
        Skip review
      </label>
      <button
        type="button"
        disabled={ats.ingesting}
        onclick={() => void ats.openResumeDialog()}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-1 disabled:opacity-50"
      >
        <FileUp class="size-3.5" />
        <span>{ats.ingesting ? "Ingesting..." : "Ingest CVs"}</span>
      </button>
      <button
        type="button"
        onclick={() => ats.openCandidateModal()}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110"
      >
        <UserPlus class="size-3.5" />
        <span>Add Candidate</span>
      </button>
    </div>
  </div>

  <!-- Search, Source & Tag Filter Dropdowns + Count -->
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="flex flex-wrap items-center gap-3">
      <div class="relative flex w-72 items-center">
        <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
        <input
          type="text"
          value={ats.searchQuery}
          placeholder='Search CVs, skills... (AND, OR, NOT, "phrase")'
          title='Supports boolean search: AND, OR, NOT, -term, "exact phrase", and ( )'
          oninput={(e) => handleTalentSearchInput((e.currentTarget as HTMLInputElement).value)}
          class="w-full rounded-md border border-surface-1 bg-mantle py-1 pr-7 pl-8 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        {#if ats.searchQuery.trim().length > 0}
          <button
            type="button"
            onclick={clearTalentSearch}
            class="absolute right-2 cursor-pointer text-overlay-0 hover:text-text"
            aria-label="Clear talent pool search"
          >
            <X class="size-3.5" />
          </button>
        {/if}
      </div>

      <div class="flex items-center gap-2 text-xs text-subtext-0">
        <span>Source</span>
        <Select
          ariaLabel="Filter by source"
          class="w-36"
          value={ats.sourceFilter ?? ""}
          onchange={(v) => void ats.setSourceFilter(v || null)}
          options={[
            { value: "", label: "All Sources" },
            ...availableSources.map((item) => ({ value: item.value, label: item.label })),
          ]}
        />
      </div>

      <div class="flex items-center gap-2 text-xs text-subtext-0">
        <span>Skill / Tag</span>
        <Select
          ariaLabel="Filter by skill or tag"
          class="w-44"
          searchable={ats.tags.length > 6}
          value={tagFilter ?? ""}
          onchange={(v) => (tagFilter = v || null)}
          options={[
            { value: "", label: "All Tags" },
            ...ats.tags.map((t) => ({ value: t.name, label: `${t.name} (${t.candidate_count})` })),
          ]}
        />
      </div>
    </div>
    <span class="text-xs text-overlay-0">
      Showing {displayedCandidates.length} candidate{displayedCandidates.length === 1 ? "" : "s"}
      {#if ats.searchQuery.trim()}
        for "{ats.searchQuery.trim()}"
      {/if}
      • Tip: drop PDF, Word, or ZIP files anywhere to ingest
    </span>
  </div>

  <!-- Bulk Selection Action Bar -->
  {#if selectedIds.size > 0}
    <TalentBulkActionBar
      selectedCount={selectedIds.size}
      visibleCount={visibleIds.length}
      {allVisibleSelected}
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
          {@const selected = focusedCandidateId === candidate.id}
          {@const checked = selectedIds.has(candidate.id)}
          {@const tags = parseTags(candidate.tags, 3)}

          <div
            role="button"
            tabindex="0"
            onclick={(e) => handleRowClick(e, candidate.id)}
            ondblclick={() => void ats.selectCandidate(candidate.id)}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                void ats.selectCandidate(candidate.id);
              }
            }}
            oncontextmenu={(e) => {
              e.preventDefault();
              candidateContextMenu = {
                x: e.clientX,
                y: e.clientY,
                candidateId: candidate.id,
              };
            }}
            class={`group grid cursor-pointer grid-cols-[36px_minmax(190px,1.25fr)_minmax(160px,1fr)_64px_minmax(125px,0.85fr)_minmax(140px,0.9fr)_minmax(160px,1.1fr)_105px] items-center border-b border-surface-0 px-4 py-2.5 transition ${
              checked
                ? "bg-blue/15"
                : selected
                  ? "bg-blue/10"
                  : "bg-base hover:bg-surface-0/50"
            }`}
          >
            <div class="flex items-center">
              <input
                type="checkbox"
                {checked}
                onclick={(e) => {
                  e.stopPropagation();
                  if (e.shiftKey) {
                    e.preventDefault();
                    selectRange(candidate.id, true);
                  }
                }}
                onchange={() => toggleOne(candidate.id)}
                aria-label={`Select ${fullName(candidate)}`}
                class={`size-3.5 cursor-pointer accent-blue transition-opacity ${
                  selectionActive
                    ? "opacity-100"
                    : "opacity-0 group-hover:opacity-100 focus:opacity-100"
                }`}
              />
            </div>
            <div class="min-w-0 pr-3">
              <div class="flex items-center gap-2">
                <span class="truncate text-sm font-semibold text-text">
                  {fullName(candidate)}
                </span>
                {#if candidate.submission_count > 0}
                  <button
                    type="button"
                    onclick={async (e) => {
                      e.stopPropagation();
                      await ats.selectCandidate(candidate.id);
                      ats.inspectorTab = "submissions";
                    }}
                    class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-full bg-surface-0 px-1.5 py-0.5 text-[0.625rem] font-semibold text-blue hover:bg-surface-1"
                    title="View job submissions"
                  >
                    <BriefcaseBusiness class="size-2.5" />
                    <span>{candidate.submission_count} job{candidate.submission_count === 1 ? "" : "s"}</span>
                  </button>
                {/if}
              </div>
              <div class="truncate text-xs text-overlay-0">
                {headline(candidate)}
              </div>
              {#if candidate.cv_snippet}
                <div
                  class="mt-1 truncate text-[0.6875rem] text-subtext-0"
                  title="Matched in CV text"
                >
                  {#each splitSnippet(candidate.cv_snippet) as part}
                    {#if part.match}
                      <mark class="rounded-sm bg-yellow/25 px-0.5 font-semibold text-yellow">
                        {part.text}
                      </mark>
                    {:else}
                      <span>{part.text}</span>
                    {/if}
                  {/each}
                </div>
              {/if}
            </div>

            <div class="min-w-0 space-y-0.5 pr-3 text-xs">
              <div class="flex items-center gap-1.5 truncate text-subtext-1">
                <Mail class="size-3 shrink-0 text-overlay-0" />
                <span class="truncate">{candidate.email ?? "—"}</span>
              </div>
              <div class="flex items-center gap-1.5 truncate text-overlay-0">
                <Phone class="size-3 shrink-0 text-overlay-0" />
                <span class="truncate">{candidate.phone ?? "—"}</span>
              </div>
            </div>

            <div class="pr-2 text-xs font-medium text-subtext-1">
              {candidate.total_experience_years != null
                ? `${candidate.total_experience_years}y`
                : "—"}
            </div>

            <div class="min-w-0 pr-3 text-xs text-subtext-1" title={candidate.location ?? undefined}>
              <span class="block truncate">{candidate.location ?? "—"}</span>
            </div>

            <div
              class="min-w-0 space-y-0.5 pr-3 text-xs"
              title={parseTopEducations(candidate).join(" • ") || undefined}
            >
              {#if parseTopEducations(candidate).length === 0}
                <span class="text-subtext-1">—</span>
              {:else}
                {#each parseTopEducations(candidate) as edu, idx}
                  <span
                    class={`block truncate ${
                      idx === 0 ? "text-subtext-1" : "text-[0.6875rem] text-overlay-0"
                    }`}
                  >
                    {edu}
                  </span>
                {/each}
              {/if}
            </div>

            <div class="flex flex-wrap gap-1 pr-3">
              {#if tags.length === 0}
                <span class="text-xs text-surface-2">No skills tagged</span>
              {:else}
                {#each tags as tag}
                  <span class="rounded bg-surface-0 px-1.5 py-0.5 text-[0.6875rem] text-blue">
                    {tag}
                  </span>
                {/each}
              {/if}
            </div>

            <div class="min-w-0 space-y-0.5">
              <span
                class={`inline-block rounded border px-2 py-0.5 text-[0.6875rem] font-semibold ${sourceBadgeClass(
                  candidate.source
                )}`}
              >
                {candidate.source}
              </span>
              <div class="text-[0.6875rem] text-overlay-0">
                {formatDate(candidate.created_at)}
              </div>
            </div>
          </div>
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
