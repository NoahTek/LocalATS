<script lang="ts">
  import {
    Check,
    ChevronDown,
    ChevronUp,
    Copy,
    ExternalLink,
    Eye,
    Loader2,
    Pencil,
    RotateCw,
    Save,
    Search,
    Trash2,
    X,
  } from "@lucide/svelte";
  import DOMPurify from "dompurify";
  import { marked } from "marked";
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
  let cvContainerRef = $state<HTMLDivElement | null>(null);
  let reparsingCv = $state(false);
  let reparseEngine = $state("ocria-nano");
  let isEditing = $state(false);
  let draftText = $state("");
  let savingCv = $state(false);

  const INACTIVE_MATCH_CLASS = "rounded-xs px-0.5 bg-yellow/30 text-yellow";
  const ACTIVE_MATCH_CLASS = "rounded-xs px-0.5 bg-peach font-bold text-on-accent";

  const activeResume = $derived(resumes[selectedResumeIndex] ?? resumes[0] ?? null);
  const effectiveCvQuery = $derived(
    cvSearchOverride !== null ? cvSearchOverride : ats.searchQuery
  );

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

  const sanitizedCvHtml = $derived.by(() => {
    const raw = activeResume?.raw_text || "";
    if (!raw) return "";
    const parsedHtml = marked.parse(raw, { async: false, gfm: true, breaks: true });
    return DOMPurify.sanitize(parsedHtml);
  });

  const cvHighlightResult = $derived.by(() => {
    if (!sanitizedCvHtml) {
      return { html: "", total: 0 };
    }
    const re = buildCvHighlightRegex(effectiveCvQuery);
    if (!re || typeof document === "undefined") {
      return { html: sanitizedCvHtml, total: 0 };
    }

    const template = document.createElement("template");
    template.innerHTML = sanitizedCvHtml;

    const walker = document.createTreeWalker(template.content, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        const parentTag = node.parentElement?.tagName;
        if (parentTag === "SCRIPT" || parentTag === "STYLE") {
          return NodeFilter.FILTER_REJECT;
        }
        return node.nodeValue ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT;
      },
    });

    const textNodes: Text[] = [];
    while (walker.nextNode()) {
      textNodes.push(walker.currentNode as Text);
    }

    let count = 0;
    for (const textNode of textNodes) {
      const text = textNode.nodeValue ?? "";
      re.lastIndex = 0;
      let last = 0;
      let m: RegExpExecArray | null;
      let fragment: DocumentFragment | null = null;

      while ((m = re.exec(text)) !== null) {
        if (m[0].length === 0) {
          re.lastIndex++;
          continue;
        }
        if (!fragment) {
          fragment = document.createDocumentFragment();
        }
        if (m.index > last) {
          fragment.appendChild(document.createTextNode(text.slice(last, m.index)));
        }
        const mark = document.createElement("mark");
        mark.dataset.cvMatchIdx = String(count);
        mark.className = INACTIVE_MATCH_CLASS;
        mark.textContent = m[0];
        fragment.appendChild(mark);
        count++;
        last = re.lastIndex;
      }

      if (fragment) {
        if (last < text.length) {
          fragment.appendChild(document.createTextNode(text.slice(last)));
        }
        textNode.replaceWith(fragment);
      }
    }

    return { html: template.innerHTML, total: count };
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
    void candidateId;
    void activeResume?.id;
    isEditing = false;
    draftText = activeResume?.raw_text ?? "";
    savingCv = false;
  });

  $effect(() => {
    const total = cvHighlightResult.total;
    if (total === 0 || activeMatchIdx >= total) {
      activeMatchIdx = 0;
    }
  });

  $effect(() => {
    void cvHighlightResult.html;
    const idx = activeMatchIdx;
    const container = cvContainerRef;
    if (!container || isEditing) return;

    const marks = container.querySelectorAll<HTMLElement>("mark[data-cv-match-idx]");
    marks.forEach((mark, i) => {
      if (i === idx) {
        mark.setAttribute("data-cv-match-active", "true");
        mark.className = ACTIVE_MATCH_CLASS;
      } else {
        mark.removeAttribute("data-cv-match-active");
        mark.className = INACTIVE_MATCH_CLASS;
      }
    });
  });

  function jumpToMatch(delta: number) {
    const total = cvHighlightResult.total;
    if (total === 0) return;
    activeMatchIdx = (activeMatchIdx + delta + total) % total;
    requestAnimationFrame(() => {
      const target = cvContainerRef?.querySelector("[data-cv-match-active='true']");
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
      case "manual":
        return "Edited";
      case "digital":
      case "off":
      default:
        return "Digital";
    }
  }

  function enterEditMode() {
    draftText = activeResume?.raw_text ?? "";
    isEditing = true;
  }

  function cancelEdit() {
    draftText = activeResume?.raw_text ?? "";
    isEditing = false;
  }

  function toggleEditMode() {
    if (isEditing) {
      cancelEdit();
    } else {
      enterEditMode();
    }
  }

  async function saveCvText() {
    if (!activeResume || savingCv) return;
    savingCv = true;
    try {
      await ats.updateCandidateResumeText(candidateId, activeResume.id, draftText);
      isEditing = false;
      ats.showNotice("success", `Updated ${activeResume.file_name}.`);
    } catch (e) {
      ats.showNotice("error", `Failed to save CV text: ${String(e)}`);
    } finally {
      savingCv = false;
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
          onclick={toggleEditMode}
          title={isEditing ? "Preview CV" : "Edit CV text"}
          aria-label={isEditing ? "Preview CV" : "Edit CV text"}
          class={`inline-flex cursor-pointer items-center justify-center rounded border p-1.5 ${
            isEditing
              ? "border-blue bg-blue/15 text-blue"
              : "border-surface-1 bg-base text-text hover:bg-surface-0"
          }`}
        >
          {#if isEditing}
            <Eye class="size-3.5" />
          {:else}
            <Pencil class="size-3.5" />
          {/if}
        </button>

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

    {#if isEditing}
      <div class="flex flex-col gap-2">
        <textarea
          bind:value={draftText}
          rows={18}
          placeholder="Enter resume markdown or plain text..."
          class="max-h-[calc(100vh-360px)] min-h-[260px] w-full resize-y rounded-lg border border-surface-1 bg-base p-3 font-mono text-xs leading-relaxed text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        ></textarea>
        <div class="flex items-center justify-end gap-2">
          <button
            type="button"
            disabled={savingCv}
            onclick={cancelEdit}
            class="inline-flex cursor-pointer items-center gap-1 rounded border border-surface-1 bg-base px-2.5 py-1 text-xs text-subtext-0 hover:text-text disabled:opacity-50"
          >
            <X class="size-3.5" />
            Cancel
          </button>
          <button
            type="button"
            disabled={savingCv}
            onclick={() => void saveCvText()}
            class="inline-flex cursor-pointer items-center gap-1 rounded bg-blue px-3 py-1 text-xs font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
          >
            {#if savingCv}
              <Loader2 class="size-3.5 animate-spin" />
            {:else}
              <Save class="size-3.5" />
            {/if}
            Save
          </button>
        </div>
      </div>
    {:else}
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

      <div
        bind:this={cvContainerRef}
        class="cv-markdown max-h-[calc(100vh-315px)] overflow-y-auto rounded-lg border border-surface-0 bg-base p-3.5 text-xs leading-relaxed text-subtext-1 select-text"
      >
        {#if !activeResume.raw_text}
          <p class="text-overlay-0 italic">No text could be extracted from this resume.</p>
        {:else}
          {@html cvHighlightResult.html}
        {/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  .cv-markdown :global(h1),
  .cv-markdown :global(h2),
  .cv-markdown :global(h3),
  .cv-markdown :global(h4) {
    color: var(--color-text);
    font-weight: 600;
    line-height: 1.35;
    margin-top: 0.9em;
    margin-bottom: 0.35em;
  }

  .cv-markdown :global(h1) {
    font-size: 1.05rem;
    border-bottom: 1px solid var(--color-surface-0);
    padding-bottom: 0.25rem;
  }

  .cv-markdown :global(h2) {
    font-size: 0.9375rem;
    border-bottom: 1px solid var(--color-surface-0);
    padding-bottom: 0.2rem;
  }

  .cv-markdown :global(h3) {
    font-size: 0.85rem;
  }

  .cv-markdown :global(h4) {
    font-size: 0.78rem;
    color: var(--color-rosewater);
  }

  .cv-markdown :global(h1:first-child),
  .cv-markdown :global(h2:first-child),
  .cv-markdown :global(h3:first-child),
  .cv-markdown :global(h4:first-child),
  .cv-markdown :global(p:first-child) {
    margin-top: 0;
  }

  .cv-markdown :global(p) {
    margin: 0.45em 0;
  }

  .cv-markdown :global(ul),
  .cv-markdown :global(ol) {
    margin: 0.45em 0;
    padding-left: 1.35em;
  }

  .cv-markdown :global(ul) {
    list-style-type: disc;
  }

  .cv-markdown :global(ol) {
    list-style-type: decimal;
  }

  .cv-markdown :global(li) {
    margin: 0.2em 0;
  }

  .cv-markdown :global(li > p) {
    margin: 0.15em 0;
  }

  .cv-markdown :global(strong) {
    color: var(--color-text);
    font-weight: 600;
  }

  .cv-markdown :global(em) {
    font-style: italic;
  }

  .cv-markdown :global(a) {
    color: var(--color-blue);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .cv-markdown :global(a:hover) {
    filter: brightness(1.15);
  }

  .cv-markdown :global(code) {
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: 0.9em;
    background-color: var(--color-surface-0);
    color: var(--color-text);
    padding: 0.1em 0.3em;
    border-radius: 0.25rem;
  }

  .cv-markdown :global(pre) {
    background-color: var(--color-mantle);
    border: 1px solid var(--color-surface-0);
    border-radius: 0.375rem;
    padding: 0.65rem 0.75rem;
    margin: 0.55em 0;
    overflow-x: auto;
  }

  .cv-markdown :global(pre code) {
    background-color: transparent;
    padding: 0;
    border-radius: 0;
    font-size: 0.6875rem;
    line-height: 1.5;
    color: var(--color-subtext-1);
  }

  .cv-markdown :global(hr) {
    border: 0;
    border-top: 1px solid var(--color-surface-0);
    margin: 0.75em 0;
  }

  .cv-markdown :global(blockquote) {
    border-left: 3px solid var(--color-surface-1);
    padding-left: 0.75rem;
    margin: 0.5em 0;
    color: var(--color-subtext-0);
  }

  .cv-markdown :global(table) {
    width: 100%;
    border-collapse: collapse;
    margin: 0.6em 0;
    font-size: 0.72rem;
  }

  .cv-markdown :global(th),
  .cv-markdown :global(td) {
    border: 1px solid var(--color-surface-0);
    padding: 0.35rem 0.5rem;
    text-align: left;
  }

  .cv-markdown :global(th) {
    background-color: var(--color-mantle);
    color: var(--color-text);
    font-weight: 600;
  }
</style>
