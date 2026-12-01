<script lang="ts">
  import type { CandidateProfile } from "../lib/api";
  import { ats } from "../lib/state.svelte";

  const sourceFilters: { value: string | null; label: string }[] = [
    { value: null, label: "All Sources" },
    { value: "naukri", label: "Naukri" },
    { value: "direct", label: "Direct" },
    { value: "bulk_sourcing", label: "Bulk Sourcing" },
    { value: "resume_ingestion", label: "CV Ingest" },
  ];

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

  function parseTags(tags: string | null): string[] {
    if (!tags) return [];
    return tags
      .split(",")
      .map((t) => t.trim())
      .filter(Boolean)
      .slice(0, 3);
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
      <button
        type="button"
        disabled={ats.ingesting}
        onclick={() => void ats.openResumeDialog()}
        class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs font-semibold text-text transition hover:bg-surface-1 disabled:opacity-50"
      >
        {ats.ingesting ? "Ingesting..." : "Bulk Ingest PDFs"}
      </button>
      <button
        type="button"
        onclick={() => (ats.showAddCandidateModal = true)}
        class="cursor-pointer rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-crust transition hover:brightness-110"
      >
        + Add Candidate
      </button>
    </div>
  </div>

  <!-- Source Filter Pills + Count -->
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="flex flex-wrap items-center gap-1.5">
      {#each sourceFilters as item (item.label)}
        {@const active = ats.sourceFilter === item.value}
        <button
          type="button"
          onclick={() => void ats.setSourceFilter(item.value)}
          class={`cursor-pointer rounded-md border px-2.5 py-1 text-xs transition ${
            active
              ? "border-blue bg-surface-0 font-semibold text-blue"
              : "border-surface-0 bg-mantle text-subtext-0 hover:text-text"
          }`}
        >
          {item.label}
        </button>
      {/each}
    </div>
    <span class="text-xs text-overlay-0">
      Showing {ats.talentPool.length} candidate{ats.talentPool.length === 1 ? "" : "s"}
      {#if ats.searchQuery.trim()}
        for "{ats.searchQuery.trim()}"
      {/if}
      • Tip: drop PDF files anywhere to ingest
    </span>
  </div>

  <!-- Table -->
  <div class="flex flex-1 flex-col overflow-hidden rounded-lg border border-surface-0 bg-mantle">
    <div class="grid grid-cols-[minmax(200px,1.2fr)_minmax(180px,1fr)_130px_minmax(180px,1.2fr)_140px] border-b border-surface-0 bg-base px-4 py-2.5 text-[11px] font-semibold tracking-wider text-subtext-0 uppercase">
      <div>Candidate</div>
      <div>Contact</div>
      <div>Source</div>
      <div>Skills & Tags</div>
      <div class="text-right">Action</div>
    </div>

    <div class="flex-1 overflow-y-auto">
      {#if ats.talentPool.length === 0}
        <div class="p-8 text-center text-sm text-overlay-0">
          No candidates match your current search or filter.
        </div>
      {:else}
        {#each ats.talentPool as candidate (candidate.id)}
          {@const selected = ats.selectedCandidateId === candidate.id}
          {@const tags = parseTags(candidate.tags)}

          <div
            role="button"
            tabindex="0"
            onclick={() => void ats.selectCandidate(candidate.id)}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                void ats.selectCandidate(candidate.id);
              }
            }}
            class={`grid cursor-pointer grid-cols-[minmax(200px,1.2fr)_minmax(180px,1fr)_130px_minmax(180px,1.2fr)_140px] items-center border-b border-surface-0 px-4 py-2.5 transition ${
              selected ? "bg-surface-0" : "bg-base hover:bg-surface-0/50"
            }`}
          >
            <div class="min-w-0 pr-3">
              <div class="truncate text-sm font-semibold text-text">
                {fullName(candidate)}
              </div>
              <div class="truncate text-xs text-overlay-0">
                {headline(candidate)}
              </div>
            </div>

            <div class="min-w-0 pr-3 text-xs">
              <div class="truncate text-subtext-1">{candidate.email ?? "—"}</div>
              <div class="truncate text-overlay-0">{candidate.phone ?? "—"}</div>
            </div>

            <div>
              <span
                class={`inline-block rounded border px-2 py-0.5 text-[11px] font-semibold ${sourceBadgeClass(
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
                  <span class="rounded bg-surface-0 px-1.5 py-0.5 text-[11px] text-blue">
                    {tag}
                  </span>
                {/each}
              {/if}
            </div>

            <div class="flex items-center justify-end gap-2">
              <button
                type="button"
                onclick={(e) => {
                  e.stopPropagation();
                  ats.submitModal = {
                    candidateId: candidate.id,
                    candidateName: fullName(candidate),
                  };
                }}
                class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-semibold text-green transition hover:bg-surface-1"
              >
                + Submit
              </button>
            </div>
          </div>
        {/each}
      {/if}
    </div>
  </div>
</div>
