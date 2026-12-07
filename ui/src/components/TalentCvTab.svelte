<script lang="ts">
  import {
    Check,
    ChevronDown,
    ChevronUp,
    Copy,
    ExternalLink,
    Loader2,
    RotateCw,
    Search,
    Trash2,
    X,
  } from "@lucide/svelte";
  import type { CandidateResume } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import Select from "./Select.svelte";

  interface Props {
    candidateId: number;
    resumes: CandidateResume[];
  }

  let { candidateId, resumes }: Props = $props();

  let selectedResumeIndex = $state(0);
  let copiedCv = $state(false);
  let confirmDeleteResumeId = $state<number | null>(null);
  let cvSearchOverride = $state<string | null>(null);
  let activeMatchIdx = $state(0);
  let cvPreRef = $state<HTMLPreElement | null>(null);
  let reparsingCv = $state(false);
  let reparseEngine = $state("ocria-nano");

  const activeResume = $derived(resumes[selectedResumeIndex] ?? resumes[0] ?? null);
  const effectiveCvQuery = $derived(
    cvSearchOverride !== null ? cvSearchOverride : ats.searchQuery
  );

  interface CvHighlightPart {
    text: string;
    match: boolean;
    matchIdx: number;
  }

  function buildCvHighlightRegex(query: string): RegExp | null {
    const patterns: string[] = [];
    let rest = query.trim();

    while (rest.length > 0) {
      if (rest.startsWith('"')) {
        const closeIdx = rest.indexOf('"', 1);
        if (closeIdx !== -1) {
          const phraseWords = rest
            .slice(1, closeIdx)
            .trim()
            .split(/\s+/)
            .filter((w) => w.length > 0)
            .map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
          if (phraseWords.length > 0) {
            patterns.push(phraseWords.join("\\s+"));
          }
          rest = rest.slice(closeIdx + 1).trimStart();
          continue;
        }
        rest = rest.slice(1).trimStart();
        continue;
      }

      const nextQuote = rest.indexOf('"');
      const unquoted = nextQuote === -1 ? rest : rest.slice(0, nextQuote);
      for (const tok of unquoted.trim().split(/\s+/)) {
        if (tok.length > 0) {
          patterns.push(tok.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
        }
      }
      rest = nextQuote === -1 ? "" : rest.slice(nextQuote).trimStart();
    }

    if (patterns.length === 0) return null;
    return new RegExp(`(${patterns.join("|")})`, "gi");
  }

  const cvHighlightResult = $derived.by(() => {
    const raw = activeResume?.raw_text || "";
    if (!raw) {
      return { parts: [] as CvHighlightPart[], total: 0 };
    }
    const re = buildCvHighlightRegex(effectiveCvQuery);
    if (!re) {
      return {
        parts: [{ text: raw, match: false, matchIdx: -1 }],
        total: 0,
      };
    }

    const parts: CvHighlightPart[] = [];
    let last = 0;
    let count = 0;
    let m: RegExpExecArray | null;
    while ((m = re.exec(raw)) !== null) {
      if (m[0].length === 0) {
        re.lastIndex++;
        continue;
      }
      if (m.index > last) {
        parts.push({ text: raw.slice(last, m.index), match: false, matchIdx: -1 });
      }
      parts.push({ text: m[0], match: true, matchIdx: count });
      count++;
      last = re.lastIndex;
    }
    if (last < raw.length) {
      parts.push({ text: raw.slice(last), match: false, matchIdx: -1 });
    }
    return { parts, total: count };
  });

  $effect(() => {
    void candidateId;
    selectedResumeIndex = 0;
    copiedCv = false;
    confirmDeleteResumeId = null;
    cvSearchOverride = null;
    activeMatchIdx = 0;
  });

  $effect(() => {
    const total = cvHighlightResult.total;
    if (total === 0 || activeMatchIdx >= total) {
      activeMatchIdx = 0;
    }
  });

  function jumpToMatch(delta: number) {
    const total = cvHighlightResult.total;
    if (total === 0) return;
    activeMatchIdx = (activeMatchIdx + delta + total) % total;
    requestAnimationFrame(() => {
      const target = cvPreRef?.querySelector("[data-cv-match-active='true']");
      target?.scrollIntoView({ block: "center", behavior: "smooth" });
    });
  }

  function formatParseMethod(method: string | undefined): string {
    switch (method) {
      case "ocria-nano":
        return "OCRia-nano";
      case "tesseract":
        return "Tesseract";
      case "indra-ocr":
        return "Indra OCR";
      case "digital":
      case "off":
      default:
        return "Digital";
    }
  }

  async function reparseActiveCv() {
    if (!activeResume || reparsingCv) return;
    reparsingCv = true;
    try {
      await ats.reparseCandidateResume(candidateId, activeResume.id, reparseEngine);
      ats.showNotice("success", `Re-parsed ${activeResume.file_name} with ${reparseEngine}.`);
    } catch (e) {
      ats.showNotice("error", `Re-parse failed: ${String(e)}`);
    } finally {
      reparsingCv = false;
    }
  }

  async function copyCvText() {
    const text = activeResume?.raw_text;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      copiedCv = true;
      setTimeout(() => (copiedCv = false), 2000);
    } catch {
      ats.showNotice("error", "Clipboard write failed.");
    }
  }
</script>

{#if !activeResume}
  <div class="rounded-lg border border-dashed border-surface-0 p-6 text-center text-xs text-overlay-0">
    No resume attached for this candidate.
  </div>
{:else}
  <div class="flex flex-col gap-3">
    <div class="flex flex-wrap items-center justify-between gap-2">
      {#if resumes.length > 1}
        <Select
          ariaLabel="Select resume"
          class="w-48"
          value={String(selectedResumeIndex)}
          onchange={(v) => (selectedResumeIndex = Number(v))}
          options={resumes.map((r, i) => ({ value: String(i), label: r.file_name }))}
        />
      {:else}
        <span class="truncate text-xs font-medium text-subtext-1">
          {activeResume.file_name}
        </span>
      {/if}

      <div class="flex items-center gap-1.5">
        <span class="whitespace-nowrap rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] font-medium text-subtext-0">
          Parsed: {formatParseMethod(activeResume.parse_method)}
        </span>

        <div class="inline-flex items-center gap-1">
          <Select
            ariaLabel="OCR model for re-parse"
            class="w-28"
            bind:value={reparseEngine}
            options={[
              { value: "ocria-nano", label: "OCRia-nano" },
              { value: "tesseract", label: "Tesseract" },
              { value: "indra-ocr", label: "Indra OCR" },
              { value: "off", label: "Digital only" },
            ]}
          />
          <button
            type="button"
            disabled={reparsingCv}
            onclick={() => void reparseActiveCv()}
            title={reparsingCv ? "Re-parsing..." : "Re-parse CV with selected model"}
            aria-label="Re-parse CV"
            class="inline-flex cursor-pointer items-center justify-center rounded border border-surface-1 bg-surface-0 p-1.5 text-text hover:bg-surface-1 disabled:opacity-50"
          >
            {#if reparsingCv}
              <Loader2 class="size-3.5 animate-spin text-blue" />
            {:else}
              <RotateCw class="size-3.5" />
            {/if}
          </button>
        </div>

        <button
          type="button"
          onclick={() => void copyCvText()}
          title={copiedCv ? "Copied!" : "Copy CV text"}
          aria-label="Copy CV text"
          class="inline-flex cursor-pointer items-center justify-center rounded border border-surface-1 bg-base p-1.5 text-text hover:bg-surface-0"
        >
          {#if copiedCv}
            <Check class="size-3.5 text-green" />
          {:else}
            <Copy class="size-3.5" />
          {/if}
        </button>

        <button
          type="button"
          onclick={() => void ats.openResumeExternal(activeResume)}
          title="Open file"
          aria-label="Open file"
          class="inline-flex cursor-pointer items-center justify-center rounded bg-blue p-1.5 text-on-accent hover:brightness-110"
        >
          <ExternalLink class="size-3.5" />
        </button>

        {#if confirmDeleteResumeId === activeResume.id}
          <button
            type="button"
            onclick={() => {
              confirmDeleteResumeId = null;
              void ats.deleteResume(activeResume.id, candidateId);
            }}
            class="cursor-pointer rounded bg-red px-2 py-1 text-[0.6875rem] font-semibold text-on-accent hover:brightness-110"
          >
            Confirm Delete
          </button>
          <button
            type="button"
            onclick={() => (confirmDeleteResumeId = null)}
            class="cursor-pointer rounded border border-surface-1 bg-base px-2 py-1 text-[0.6875rem] text-subtext-0 hover:text-text"
          >
            Cancel
          </button>
        {:else}
          <button
            type="button"
            onclick={() => (confirmDeleteResumeId = activeResume.id)}
            title="Delete CV"
            aria-label="Delete CV"
            class="inline-flex cursor-pointer items-center justify-center rounded border border-surface-1 bg-base p-1.5 text-subtext-0 hover:border-red hover:text-red"
          >
            <Trash2 class="size-3.5" />
          </button>
        {/if}
      </div>
    </div>

    <!-- In-CV Keyword Search & Highlight Bar -->
    <div class="flex items-center gap-1.5 rounded-md border border-surface-0 bg-base px-2.5 py-1.5 text-xs">
      <Search class="size-3.5 shrink-0 text-overlay-0" />
      <input
        type="text"
        value={effectiveCvQuery}
        oninput={(e) => {
          cvSearchOverride = (e.currentTarget as HTMLInputElement).value;
          activeMatchIdx = 0;
        }}
        onkeydown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            jumpToMatch(e.shiftKey ? -1 : 1);
          }
        }}
        placeholder="Highlight keywords in CV..."
        class="min-w-0 flex-1 bg-transparent text-xs text-text placeholder:text-overlay-0 focus:outline-none"
      />
      {#if effectiveCvQuery.trim()}
        <span class="shrink-0 text-[0.6875rem] text-subtext-0">
          {cvHighlightResult.total > 0
            ? `${activeMatchIdx + 1}/${cvHighlightResult.total}`
            : "0"}
        </span>
        <button
          type="button"
          disabled={cvHighlightResult.total === 0}
          onclick={() => jumpToMatch(-1)}
          class="cursor-pointer rounded bg-surface-0 p-1 text-text hover:bg-surface-1 disabled:opacity-40"
          title="Previous match"
          aria-label="Previous match"
        >
          <ChevronUp class="size-3" />
        </button>
        <button
          type="button"
          disabled={cvHighlightResult.total === 0}
          onclick={() => jumpToMatch(1)}
          class="cursor-pointer rounded bg-surface-0 p-1 text-text hover:bg-surface-1 disabled:opacity-40"
          title="Next match"
          aria-label="Next match"
        >
          <ChevronDown class="size-3" />
        </button>
        <button
          type="button"
          onclick={() => (cvSearchOverride = "")}
          class="cursor-pointer p-0.5 text-overlay-0 hover:text-text"
          title="Clear CV highlight"
          aria-label="Clear CV highlight"
        >
          <X class="size-3" />
        </button>
      {/if}
    </div>

    <pre
      bind:this={cvPreRef}
      class="max-h-[calc(100vh-315px)] overflow-y-auto rounded-lg border border-surface-0 bg-base p-3 font-mono text-[0.6875rem] leading-relaxed whitespace-pre-wrap text-subtext-1 select-text"
    >{#if !activeResume.raw_text}No text could be extracted from this resume.{:else}{#each cvHighlightResult.parts as part}{#if part.match}<mark
            data-cv-match-active={part.matchIdx === activeMatchIdx ? "true" : undefined}
            class={`rounded-xs px-0.5 ${
              part.matchIdx === activeMatchIdx
                ? "bg-peach font-bold text-on-accent"
                : "bg-yellow/30 text-yellow"
            }`}
          >{part.text}</mark>{:else}{part.text}{/if}{/each}{/if}</pre>
  </div>
{/if}
