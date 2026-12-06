<script lang="ts">
  import { BriefcaseBusiness, Download, FileUp, Mail, Pencil, Phone, Search, Send, Trash2, UserPlus, X } from "@lucide/svelte";
  import { isTauri, type CandidateProfile } from "../lib/api";
  import { formatDate, parseTags } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import ContextMenu from "./ContextMenu.svelte";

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

  // Bulk Edit Modal state
  let showBulkEditModal = $state(false);
  let applySource = $state(false);
  let editSource = $state("bulk_sourcing");
  let applyTitle = $state(false);
  let editTitle = $state("");
  let applyCompany = $state(false);
  let editCompany = $state("");
  let applyTags = $state(false);
  let editTags = $state("");
  let editTagMode = $state<"append" | "replace">("append");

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

  function openBulkEdit() {
    applySource = false;
    editSource = "bulk_sourcing";
    applyTitle = false;
    editTitle = "";
    applyCompany = false;
    editCompany = "";
    applyTags = false;
    editTags = "";
    editTagMode = "append";
    showBulkEditModal = true;
  }

  async function submitBulkEdit(e: SubmitEvent) {
    e.preventDefault();
    if (!applySource && !applyTitle && !applyCompany && !applyTags) {
      showBulkEditModal = false;
      return;
    }
    bulkBusy = true;
    try {
      await ats.bulkUpdateCandidates(Array.from(selectedIds), {
        source: applySource ? editSource : undefined,
        current_title: applyTitle ? (editTitle.trim() || null) : undefined,
        current_company: applyCompany ? (editCompany.trim() || null) : undefined,
        tags: applyTags ? (editTags.trim() || null) : undefined,
        tagMode: editTagMode,
      });
      showBulkEditModal = false;
      clearSelection();
    } finally {
      bulkBusy = false;
    }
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

  function csvEscape(value: string | number | null | undefined): string {
    const str = value === null || value === undefined ? "" : String(value);
    if (/[",\r\n]/.test(str)) {
      return `"${str.replace(/"/g, '""')}"`;
    }
    return str;
  }

  async function exportSelectedCsv() {
    const selected = ats.talentPool.filter((c) => selectedIds.has(c.id));
    if (selected.length === 0) return;

    const headers = [
      "First Name",
      "Last Name",
      "Title",
      "Company",
      "Email",
      "Phone",
      "LinkedIn",
      "Source",
      "Skills & Tags",
      "Submissions",
      "Date Added",
    ];
    const rows = selected.map((c) =>
      [
        c.first_name,
        c.last_name,
        c.current_title,
        c.current_company,
        c.email,
        c.phone,
        c.linkedin_url,
        c.source,
        c.tags,
        c.submission_count,
        c.created_at,
      ]
        .map(csvEscape)
        .join(",")
    );
    const csv = [headers.join(","), ...rows].join("\r\n");
    const suggestedName = `localats-candidates-${new Date().toISOString().slice(0, 10)}.csv`;

    if (isTauri) {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const { invoke } = await import("@tauri-apps/api/core");
      const chosenPath = await save({
        defaultPath: suggestedName,
        filters: [{ name: "CSV", extensions: ["csv"] }],
      });
      if (!chosenPath) return;
      await invoke("save_text_file", { path: chosenPath, contents: csv });
      ats.showNotice("success", `Exported ${selected.length} candidate${selected.length === 1 ? "" : "s"} to CSV.`);
      return;
    }

    const blob = new Blob([csv], { type: "text/csv;charset=utf-8;" });

    const picker = (
      window as unknown as {
        showSaveFilePicker?: (opts?: {
          suggestedName?: string;
          types?: { description?: string; accept: Record<string, string[]> }[];
        }) => Promise<{
          createWritable: () => Promise<{
            write: (data: Blob) => Promise<void>;
            close: () => Promise<void>;
          }>;
        }>;
      }
    ).showSaveFilePicker;

    if (picker) {
      try {
        const handle = await picker({
          suggestedName,
          types: [{ description: "CSV File", accept: { "text/csv": [".csv"] } }],
        });
        const writable = await handle.createWritable();
        await writable.write(blob);
        await writable.close();
        ats.showNotice("success", `Exported ${selected.length} candidate${selected.length === 1 ? "" : "s"} to CSV.`);
        return;
      } catch (e) {
        if (e instanceof DOMException && e.name === "AbortError") {
          return;
        }
        // Fall through to standard download if picker fails
      }
    }

    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = suggestedName;
    document.body.appendChild(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);
    ats.showNotice("success", `Exported ${selected.length} candidate${selected.length === 1 ? "" : "s"} to CSV.`);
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
        onclick={() => (ats.showAddCandidateModal = true)}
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

      <label class="flex items-center gap-2 text-xs text-subtext-0">
        <span>Source</span>
        <select
          value={ats.sourceFilter ?? ""}
          onchange={(e) => {
            const val = (e.currentTarget as HTMLSelectElement).value;
            void ats.setSourceFilter(val || null);
          }}
          class="cursor-pointer rounded-md border border-surface-1 bg-mantle px-2.5 py-1 text-xs text-text focus:border-blue focus:outline-none"
        >
          <option value="">All Sources</option>
          {#each availableSources as item (item.value)}
            <option value={item.value}>{item.label}</option>
          {/each}
        </select>
      </label>

      <label class="flex items-center gap-2 text-xs text-subtext-0">
        <span>Skill / Tag</span>
        <select
          value={tagFilter ?? ""}
          onchange={(e) => {
            const val = (e.currentTarget as HTMLSelectElement).value;
            tagFilter = val || null;
          }}
          class="cursor-pointer rounded-md border border-surface-1 bg-mantle px-2.5 py-1 text-xs text-text focus:border-blue focus:outline-none"
        >
          <option value="">All Tags</option>
          {#each ats.tags as t (t.id)}
            <option value={t.name}>{t.name} ({t.candidate_count})</option>
          {/each}
        </select>
      </label>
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
    <div class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-blue/50 bg-blue/10 px-4 py-2">
      <div class="flex items-center gap-3 text-xs">
        <span class="font-semibold text-blue">
          {selectedIds.size} candidate{selectedIds.size === 1 ? "" : "s"} selected
        </span>
        {#if !allVisibleSelected && visibleIds.length > 0}
          <button
            type="button"
            onclick={toggleAllVisible}
            class="cursor-pointer font-medium text-text underline hover:text-blue"
          >
            Select all {visibleIds.length}
          </button>
        {/if}
        <button
          type="button"
          onclick={clearSelection}
          class="cursor-pointer text-subtext-0 hover:text-text"
        >
          Clear
        </button>
      </div>

      <div class="flex items-center gap-2">
        <button
          type="button"
          disabled={bulkBusy}
          onclick={() => {
            const ids = Array.from(selectedIds);
            if (ids.length === 0) return;
            ats.submitModal = {
              candidateId: ids[0],
              candidateIds: ids,
              candidateName: `${ids.length} selected candidate${ids.length === 1 ? "" : "s"}`,
            };
          }}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-2.5 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
        >
          <Send class="size-3" />
          <span>Submit to Job</span>
        </button>

        <button
          type="button"
          disabled={bulkBusy}
          onclick={openBulkEdit}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-semibold text-text transition hover:bg-surface-1 disabled:opacity-50"
        >
          <Pencil class="size-3" />
          <span>Edit Selected</span>
        </button>

        <button
          type="button"
          disabled={bulkBusy}
          onclick={exportSelectedCsv}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-semibold text-text transition hover:bg-surface-1 disabled:opacity-50"
        >
          <Download class="size-3" />
          <span>Export CSV</span>
        </button>

        {#if confirmBulkDelete}
          <button
            type="button"
            disabled={bulkBusy}
            onclick={() => void executeBulkDelete()}
            class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-red px-2.5 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
          >
            <Trash2 class="size-3" />
            <span>{bulkBusy ? "Deleting..." : `Confirm Delete (${selectedIds.size})`}</span>
          </button>
          <button
            type="button"
            disabled={bulkBusy}
            onclick={() => (confirmBulkDelete = false)}
            class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs text-subtext-0 hover:text-text disabled:opacity-50"
          >
            Cancel
          </button>
        {:else}
          <button
            type="button"
            disabled={bulkBusy}
            onclick={() => (confirmBulkDelete = true)}
            class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-red/40 bg-red/10 px-2.5 py-1 text-xs font-semibold text-red transition hover:bg-red/20 disabled:opacity-50"
          >
            <Trash2 class="size-3" />
            <span>Delete Selected</span>
          </button>
        {/if}
      </div>
    </div>
  {/if}

  <!-- Table -->
  <div class="flex-1 overflow-auto rounded-lg border border-surface-0 bg-mantle">
    <div class="sticky top-0 z-10 grid min-w-[800px] grid-cols-[36px_minmax(180px,1.2fr)_minmax(170px,1fr)_120px_minmax(170px,1.2fr)_110px] items-center border-b border-surface-0 bg-base px-4 py-2.5 text-[0.6875rem] font-semibold tracking-wider text-subtext-0 uppercase">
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
      <div>Source</div>
      <div>Skills & Tags</div>
      <div>Date Added</div>
    </div>

    <div class="min-w-[800px]">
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
            class={`group grid cursor-pointer grid-cols-[36px_minmax(180px,1.2fr)_minmax(170px,1fr)_120px_minmax(170px,1.2fr)_110px] items-center border-b border-surface-0 px-4 py-2.5 transition ${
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

            <div>
              <span
                class={`inline-block rounded border px-2 py-0.5 text-[0.6875rem] font-semibold ${sourceBadgeClass(
                  candidate.source
                )}`}
              >
                {candidate.source}
              </span>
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

            <div class="text-xs text-subtext-0">
              {formatDate(candidate.created_at)}
            </div>
          </div>
        {/each}
      {/if}
    </div>
  </div>
</div>

{#if showBulkEditModal}
  <div class="fixed inset-0 z-50 flex items-center justify-center bg-crust/75 p-4 backdrop-blur-xs">
    <div class="w-full max-w-md rounded-xl border border-surface-1 bg-mantle shadow-2xl">
      <div class="flex items-center justify-between border-b border-surface-0 px-4 py-3">
        <h2 class="text-sm font-bold text-text">
          Bulk Edit {selectedIds.size} Candidate{selectedIds.size === 1 ? "" : "s"}
        </h2>
        <button
          type="button"
          onclick={() => (showBulkEditModal = false)}
          class="cursor-pointer rounded p-1 text-overlay-0 hover:bg-surface-0 hover:text-text"
          aria-label="Close bulk edit modal"
        >
          <X class="size-4" />
        </button>
      </div>

      <form onsubmit={submitBulkEdit} class="space-y-3 p-4 text-xs">
        <p class="text-[0.6875rem] text-subtext-0">
          Check only the fields you want to update across all selected candidates.
        </p>

        <!-- Source -->
        <div class="rounded-md border border-surface-0 bg-base p-2.5">
          <label class="flex cursor-pointer items-center gap-2 font-semibold text-text">
            <input type="checkbox" bind:checked={applySource} class="accent-blue" />
            <span>Update Source</span>
          </label>
          {#if applySource}
            <select
              bind:value={editSource}
              class="mt-2 w-full rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text focus:border-blue focus:outline-none"
            >
              <option value="naukri">Naukri</option>
              <option value="direct">Direct</option>
              <option value="bulk_sourcing">Bulk Sourcing</option>
              <option value="resume_ingestion">CV Ingest</option>
              <option value="linkedin">LinkedIn</option>
              <option value="referral">Referral</option>
            </select>
          {/if}
        </div>

        <!-- Current Title -->
        <div class="rounded-md border border-surface-0 bg-base p-2.5">
          <label class="flex cursor-pointer items-center gap-2 font-semibold text-text">
            <input type="checkbox" bind:checked={applyTitle} class="accent-blue" />
            <span>Update Current Title</span>
          </label>
          {#if applyTitle}
            <input
              type="text"
              bind:value={editTitle}
              placeholder="e.g. Equity Dealer (leave empty to clear)"
              class="mt-2 w-full rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text focus:border-blue focus:outline-none"
            />
          {/if}
        </div>

        <!-- Current Company -->
        <div class="rounded-md border border-surface-0 bg-base p-2.5">
          <label class="flex cursor-pointer items-center gap-2 font-semibold text-text">
            <input type="checkbox" bind:checked={applyCompany} class="accent-blue" />
            <span>Update Current Company</span>
          </label>
          {#if applyCompany}
            <input
              type="text"
              bind:value={editCompany}
              placeholder="e.g. Sharekhan (leave empty to clear)"
              class="mt-2 w-full rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text focus:border-blue focus:outline-none"
            />
          {/if}
        </div>

        <!-- Tags -->
        <div class="rounded-md border border-surface-0 bg-base p-2.5">
          <label class="flex cursor-pointer items-center gap-2 font-semibold text-text">
            <input type="checkbox" bind:checked={applyTags} class="accent-blue" />
            <span>Update Skills & Tags</span>
          </label>
          {#if applyTags}
            <div class="mt-2 space-y-2">
              <div class="flex items-center gap-3 text-[0.6875rem] text-subtext-0">
                <label class="flex cursor-pointer items-center gap-1">
                  <input type="radio" bind:group={editTagMode} value="append" class="accent-blue" />
                  Append to existing
                </label>
                <label class="flex cursor-pointer items-center gap-1">
                  <input type="radio" bind:group={editTagMode} value="replace" class="accent-blue" />
                  Replace existing
                </label>
              </div>
              <input
                type="text"
                bind:value={editTags}
                placeholder="Comma-separated, e.g. Equity, NISM, Derivatives"
                class="w-full rounded border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs text-text focus:border-blue focus:outline-none"
              />
            </div>
          {/if}
        </div>

        <div class="flex justify-end gap-2 pt-2">
          <button
            type="button"
            disabled={bulkBusy}
            onclick={() => (showBulkEditModal = false)}
            class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs text-subtext-0 hover:text-text"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={bulkBusy}
            class="cursor-pointer rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
          >
            {bulkBusy ? "Applying..." : `Apply to ${selectedIds.size}`}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}

{#if candidateContextMenu}
  {@const menu = candidateContextMenu}
  {@const targetCandidate = ats.talentPool.find((c) => c.id === menu.candidateId)}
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
