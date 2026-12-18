<script lang="ts">
  import { BriefcaseBusiness, Mail, Phone } from "@lucide/svelte";
  import type { CandidatePoolEntry, CandidateProfile, EducationEntry } from "../../lib/api";
  import { formatDate, parseTags } from "../../lib/format";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    candidate: CandidatePoolEntry;
    selected: boolean;
    checked: boolean;
    selectionActive: boolean;
    onRowClick: (e: MouseEvent) => void;
    onDoubleClick: () => void;
    onContextMenu: (e: MouseEvent) => void;
    onCheckboxClick: (e: MouseEvent) => void;
    onCheckboxToggle: () => void;
  }

  let {
    candidate,
    selected,
    checked,
    selectionActive,
    onRowClick,
    onDoubleClick,
    onContextMenu,
    onCheckboxClick,
    onCheckboxToggle,
  }: Props = $props();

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

  const tags = $derived(parseTags(candidate.tags, 3));
  const educations = $derived(parseTopEducations(candidate));
</script>

<div
  role="group"
  oncontextmenu={onContextMenu}
  class={`group relative grid cursor-pointer grid-cols-[36px_minmax(190px,1.25fr)_minmax(160px,1fr)_64px_minmax(125px,0.85fr)_minmax(140px,0.9fr)_minmax(160px,1.1fr)_105px] items-center border-b border-surface-0 px-4 py-2.5 transition ${
    checked
      ? "bg-blue/15"
      : selected
        ? "bg-blue/10"
        : "bg-base hover:bg-surface-0/50"
  }`}
>
  <div class="relative z-10 flex items-center">
    <input
      type="checkbox"
      {checked}
      onclick={onCheckboxClick}
      onchange={onCheckboxToggle}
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
      <button
        type="button"
        onclick={onRowClick}
        ondblclick={onDoubleClick}
        onkeydown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            onDoubleClick();
          }
        }}
        class="min-w-0 cursor-pointer truncate text-left text-sm font-semibold text-text outline-none after:absolute after:inset-0"
      >
        {fullName(candidate)}
      </button>
      {#if candidate.submission_count > 0}
        <button
          type="button"
          onclick={async (e) => {
            e.stopPropagation();
            await ats.selectCandidate(candidate.id);
            ats.inspectorTab = "submissions";
          }}
          class="relative z-10 inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-full bg-surface-0 px-1.5 py-0.5 text-[0.625rem] font-semibold text-blue hover:bg-surface-1"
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
    title={educations.join(" • ") || undefined}
  >
    {#if educations.length === 0}
      <span class="text-subtext-1">—</span>
    {:else}
      {#each educations as edu, idx}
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
