<script lang="ts">
  import { onMount } from "svelte";
  import { Check, Cpu, ExternalLink, Info, Palette, Pencil, Plus, RefreshCw, ScanText, Search, Tag, Trash2, X } from "@lucide/svelte";
  import { api, isTauri, type UpdateCheckResult } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import { FONT_SIZE_OPTIONS, themeStore } from "../lib/theme.svelte";
  import ThemePicker from "./ThemePicker.svelte";

  type OcrOption = {
    id: string;
    label: string;
    description: string;
    badge?: string;
  };

  const ocrOptions: OcrOption[] = [
    {
      id: "ocria-nano",
      label: "OCRia-nano (lit)",
      description: "Fast local CPU OCR via LiteParse. Best speed-to-accuracy balance.",
      badge: "Default",
    },
    {
      id: "tesseract",
      label: "Tesseract (lit --ocr-backend tesseract)",
      description: "Classic CPU OCR executed through LiteParse.",
    },
    {
      id: "indra-ocr",
      label: "Indra OCR (indra-ocr)",
      description: "Slower per page, with strong multi-column layout and Markdown recovery.",
    },
    {
      id: "off",
      label: "Off (Digital text only)",
      description: "Disable OCR fallback; scanned or corrupted-CMap PDFs will not be OCR'd.",
    },
  ];

  const APP_VERSION = typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.2.1";
  let checkingUpdates = $state(false);
  let updateResult = $state<UpdateCheckResult | null>(null);
  let updateError = $state<string | null>(null);

  async function handleCheckUpdates() {
    checkingUpdates = true;
    updateError = null;
    try {
      updateResult = await api.checkForUpdates(APP_VERSION);
    } catch (e) {
      updateError = e instanceof Error ? e.message : String(e);
    } finally {
      checkingUpdates = false;
    }
  }

  let sourceSearch = $state("");
  let newSourceLabel = $state("");
  let editingSourceId = $state<number | null>(null);
  let editingSourceLabel = $state("");
  let confirmDeleteSourceId = $state<number | null>(null);

  async function handleAddSource(e: SubmitEvent) {
    e.preventDefault();
    if (!newSourceLabel.trim()) return;
    const created = await ats.createSource(newSourceLabel);
    if (created) newSourceLabel = "";
  }

  async function handleSaveSource(sourceId: number) {
    if (!editingSourceLabel.trim()) return;
    const updated = await ats.updateSource(sourceId, editingSourceLabel);
    if (updated) {
      editingSourceId = null;
      editingSourceLabel = "";
    }
  }

  let tagSearch = $state("");
  let newTagName = $state("");
  let editingTagId = $state<number | null>(null);
  let editingTagName = $state("");
  let confirmDeleteTagId = $state<number | null>(null);

  async function handleAddTag(e: SubmitEvent) {
    e.preventDefault();
    if (!newTagName.trim()) return;
    const created = await ats.createTag(newTagName);
    if (created) newTagName = "";
  }

  async function handleSaveTag(tagId: number) {
    if (!editingTagName.trim()) return;
    const updated = await ats.updateTag(tagId, editingTagName);
    if (updated) {
      editingTagId = null;
      editingTagName = "";
    }
  }

  const filteredSources = $derived(
    sourceSearch.trim()
      ? ats.sources.filter(
          (s) =>
            s.label.toLowerCase().includes(sourceSearch.trim().toLowerCase()) ||
            s.key.toLowerCase().includes(sourceSearch.trim().toLowerCase())
        )
      : ats.sources
  );

  const filteredTags = $derived(
    tagSearch.trim()
      ? ats.tags.filter((t) =>
          t.name.toLowerCase().includes(tagSearch.trim().toLowerCase())
        )
      : ats.tags
  );

  let selectedOcr = $state("ocria-nano");
  let loadingOcr = $state(true);
  let savingOcr = $state(false);

  onMount(async () => {
    try {
      selectedOcr = await api.getOcrEngine();
    } catch (e) {
      ats.showNotice("error", `Failed to load OCR setting: ${String(e)}`);
    } finally {
      loadingOcr = false;
    }
  });

  async function selectOcrEngine(engine: string) {
    if (savingOcr || engine === selectedOcr) return;
    const prev = selectedOcr;
    selectedOcr = engine;
    savingOcr = true;
    try {
      selectedOcr = await api.setOcrEngine(engine);
      ats.showNotice("success", `OCR engine set to ${selectedOcr}.`);
    } catch (e) {
      selectedOcr = prev;
      ats.showNotice("error", `Failed to save OCR setting: ${String(e)}`);
    } finally {
      savingOcr = false;
    }
  }
</script>

<div class="flex flex-1 flex-col overflow-y-auto bg-base p-6">
  <div class="mx-auto flex w-full max-w-2xl flex-col gap-6">
    <div>
      <h1 class="text-base font-bold text-text">Settings</h1>
      <p class="mt-0.5 text-xs text-subtext-0">
        Customize workspace appearance and local resume parsing options.
      </p>
    </div>

    <!-- Appearance Section -->
    <section class="rounded-lg border border-surface-0 bg-mantle p-4">
      <div class="flex items-start gap-2.5">
        <Palette class="mt-0.5 size-4 shrink-0 text-blue" />
        <div class="flex-1">
          <h2 class="text-sm font-semibold text-text">Appearance</h2>
          <p class="mt-0.5 text-xs text-subtext-0">
            Customize workspace theme and layout preferences.
          </p>

          <div class="mt-3 flex flex-col gap-2">
            <div class="flex items-center justify-between gap-4 rounded-md border border-surface-0 bg-base px-3.5 py-3">
              <div>
                <h3 class="text-xs font-semibold text-text">Theme</h3>
                <p class="mt-0.5 text-xs text-subtext-0">
                  Choose your color theme and light/dark mode.
                </p>
              </div>
              <ThemePicker placement="header" />
            </div>

            <div class="flex items-center justify-between gap-4 rounded-md border border-surface-0 bg-base px-3.5 py-3">
              <div>
                <h3 class="text-xs font-semibold text-text">Font Size</h3>
                <p class="mt-0.5 text-xs text-subtext-0">
                  Scale interface text and spacing across the workspace.
                </p>
              </div>
              <div class="inline-flex rounded-md border border-surface-1 bg-mantle p-0.5" role="group" aria-label="Font size">
                {#each FONT_SIZE_OPTIONS as option (option.id)}
                  {@const active = themeStore.fontSize === option.id}
                  <button
                    type="button"
                    onclick={() => themeStore.setFontSize(option.id)}
                    class={`cursor-pointer rounded px-2.5 py-1 text-xs font-medium transition ${
                      active
                        ? "bg-blue font-semibold text-on-accent"
                        : "text-subtext-0 hover:text-text"
                    }`}
                    title={`${option.label} (${option.px}px base)`}
                  >
                    {option.label}
                  </button>
                {/each}
              </div>
            </div>

            <div class="flex items-center justify-between gap-4 rounded-md border border-surface-0 bg-base px-3.5 py-3">
              <div>
                <h3 class="text-xs font-semibold text-text">Collapsed Inspector Tabs</h3>
                <p class="mt-0.5 text-xs text-subtext-0">
                  Show open tab labels in the collapsed inspector rail.
                </p>
              </div>
              <button
                type="button"
                role="switch"
                aria-checked={ats.showCollapsedInspectorTabs}
                aria-label="Toggle collapsed inspector tabs"
                onclick={() => ats.setShowCollapsedInspectorTabs(!ats.showCollapsedInspectorTabs)}
                class={`relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
                  ats.showCollapsedInspectorTabs ? "bg-blue" : "bg-surface-1"
                }`}
              >
                <span
                  class={`inline-block size-3.5 rounded-full bg-base transition-transform ${
                    ats.showCollapsedInspectorTabs ? "translate-x-4.5" : "translate-x-1"
                  }`}
                ></span>
              </button>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- OCR Section -->
    <section class="rounded-lg border border-surface-0 bg-mantle p-4">
      <div class="flex items-start gap-2.5">
        <ScanText class="mt-0.5 size-4 shrink-0 text-blue" />
        <div class="flex-1">
          <div class="flex items-center justify-between gap-2">
            <h2 class="text-sm font-semibold text-text">OCR Model</h2>
            {#if loadingOcr}
              <span class="text-[0.6875rem] text-subtext-0">Loading...</span>
            {:else if savingOcr}
              <span class="text-[0.6875rem] text-blue">Saving...</span>
            {/if}
          </div>
          <p class="mt-0.5 text-xs text-subtext-0">
            Used automatically only when digital PDF text is missing, scanned, or has a corrupted font CMap.
          </p>

          <div class="mt-3 flex flex-col gap-2">
            {#each ocrOptions as opt (opt.id)}
              {@const active = selectedOcr === opt.id}
              <button
                type="button"
                disabled={loadingOcr || savingOcr}
                onclick={() => void selectOcrEngine(opt.id)}
                class={`flex w-full cursor-pointer items-start justify-between gap-3 rounded-md border px-3 py-2.5 text-left transition disabled:opacity-60 ${
                  active
                    ? "border-blue bg-surface-0/70"
                    : "border-surface-0 bg-base/60 hover:border-surface-1 hover:bg-surface-0/40"
                }`}
              >
                <div class="flex items-start gap-2.5">
                  <Cpu class={`mt-0.5 size-3.5 shrink-0 ${active ? "text-blue" : "text-subtext-0"}`} />
                  <div>
                    <div class="flex items-center gap-2">
                      <span class="text-xs font-semibold text-text">{opt.label}</span>
                      {#if opt.badge}
                        <span class="rounded bg-blue/15 px-1.5 py-0.5 text-[0.625rem] font-medium text-blue">
                          {opt.badge}
                        </span>
                      {/if}
                    </div>
                    <p class="mt-0.5 text-[0.6875rem] text-subtext-0">{opt.description}</p>
                  </div>
                </div>
                {#if active}
                  <Check class="mt-0.5 size-4 shrink-0 text-blue" />
                {/if}
              </button>
            {/each}
          </div>
        </div>
      </div>
    </section>

    <!-- Candidate Sources Section -->
    <section class="rounded-lg border border-surface-0 bg-mantle p-4">
      <div class="flex items-start gap-2.5">
        <Tag class="mt-0.5 size-4 shrink-0 text-blue" />
        <div class="flex-1">
          <h2 class="text-sm font-semibold text-text">Candidate Sources</h2>
          <p class="mt-0.5 text-xs text-subtext-0">
            Manage sourcing channels used when adding, ingesting, or filtering candidates.
          </p>

          <div class="mt-3 flex flex-wrap items-center gap-2">
            <div class="relative min-w-[140px] flex-1">
              <Search class="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-overlay-0" />
              <input
                type="text"
                bind:value={sourceSearch}
                placeholder="Filter sources..."
                class="w-full rounded-md border border-surface-1 bg-base py-1.5 pl-8 pr-3 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
              />
            </div>
            <form onsubmit={handleAddSource} class="flex flex-1 items-center gap-2">
              <input
                type="text"
                bind:value={newSourceLabel}
                placeholder="New source name..."
                class="min-w-[140px] flex-1 rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
              />
              <button
                type="submit"
                disabled={!newSourceLabel.trim()}
                class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-40"
              >
                <Plus class="size-3.5" />
                <span>Add Source</span>
              </button>
            </form>
          </div>

          <div class="mt-2.5 max-h-60 divide-y divide-surface-0 overflow-y-auto rounded-md border border-surface-0 bg-base">
            {#each filteredSources as src (src.id)}
              <div class="flex items-center justify-between gap-2 px-3 py-2 text-xs">
                {#if editingSourceId === src.id}
                  <div class="flex flex-1 items-center gap-2">
                    <input
                      type="text"
                      bind:value={editingSourceLabel}
                      class="flex-1 rounded border border-surface-1 bg-mantle px-2 py-1 text-xs text-text focus:border-blue focus:outline-none"
                    />
                    <button
                      type="button"
                      onclick={() => void handleSaveSource(src.id)}
                      class="cursor-pointer rounded bg-green px-2 py-1 text-[0.6875rem] font-semibold text-on-accent"
                    >
                      Save
                    </button>
                    <button
                      type="button"
                      onclick={() => (editingSourceId = null)}
                      class="cursor-pointer p-1 text-subtext-0 hover:text-text"
                    >
                      <X class="size-3.5" />
                    </button>
                  </div>
                {:else}
                  <div class="flex items-center gap-2">
                    <span class="font-medium text-text">{src.label}</span>
                    <span class="rounded bg-surface-0 px-1.5 py-0.5 font-mono text-[0.625rem] text-overlay-0">
                      {src.key}
                    </span>
                  </div>
                  <div class="flex items-center gap-1.5">
                    <button
                      type="button"
                      onclick={() => {
                        editingSourceId = src.id;
                        editingSourceLabel = src.label;
                      }}
                      class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-text"
                      title="Rename source"
                    >
                      <Pencil class="size-3.5" />
                    </button>
                    {#if src.key !== "direct"}
                      {#if confirmDeleteSourceId === src.id}
                        <button
                          type="button"
                          onclick={() => {
                            confirmDeleteSourceId = null;
                            void ats.deleteSource(src.id);
                          }}
                          class="cursor-pointer rounded bg-red px-2 py-0.5 text-[0.6875rem] font-semibold text-on-accent"
                        >
                          Confirm
                        </button>
                        <button
                          type="button"
                          onclick={() => (confirmDeleteSourceId = null)}
                          class="cursor-pointer text-[0.6875rem] text-subtext-0 hover:text-text"
                        >
                          Cancel
                        </button>
                      {:else}
                        <button
                          type="button"
                          onclick={() => (confirmDeleteSourceId = src.id)}
                          class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-red"
                          title="Delete source"
                        >
                          <Trash2 class="size-3.5" />
                        </button>
                      {/if}
                    {/if}
                  </div>
                {/if}
              </div>
            {/each}
          </div>
        </div>
      </div>
    </section>

    <!-- Skills & Tags Section -->
    <section class="rounded-lg border border-surface-0 bg-mantle p-4">
      <div class="flex items-start gap-2.5">
        <Tag class="mt-0.5 size-4 shrink-0 text-blue" />
        <div class="flex-1">
          <div class="flex items-center justify-between gap-2">
            <h2 class="text-sm font-semibold text-text">Skills &amp; Tags</h2>
            <span class="text-[0.6875rem] text-overlay-0">{ats.tags.length} tags</span>
          </div>
          <p class="mt-0.5 text-xs text-subtext-0">
            Rename or delete tags globally across all candidates.
          </p>

          <div class="mt-3 flex flex-wrap items-center gap-2">
            <div class="relative min-w-[140px] flex-1">
              <Search class="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-overlay-0" />
              <input
                type="text"
                bind:value={tagSearch}
                placeholder="Filter tags..."
                class="w-full rounded-md border border-surface-1 bg-base py-1.5 pl-8 pr-3 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
              />
            </div>
            <form onsubmit={handleAddTag} class="flex flex-1 items-center gap-2">
              <input
                type="text"
                bind:value={newTagName}
                placeholder="New tag name..."
                class="min-w-[140px] flex-1 rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
              />
              <button
                type="submit"
                disabled={!newTagName.trim()}
                class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-40"
              >
                <Plus class="size-3.5" />
                <span>Add Tag</span>
              </button>
            </form>
          </div>

          <div class="mt-2.5 max-h-60 divide-y divide-surface-0 overflow-y-auto rounded-md border border-surface-0 bg-base">
            {#each filteredTags as tag (tag.id)}
              <div class="flex items-center justify-between gap-2 px-3 py-2 text-xs">
                {#if editingTagId === tag.id}
                  <div class="flex flex-1 items-center gap-2">
                    <input
                      type="text"
                      bind:value={editingTagName}
                      class="flex-1 rounded border border-surface-1 bg-mantle px-2 py-1 text-xs text-text focus:border-blue focus:outline-none"
                    />
                    <button
                      type="button"
                      onclick={() => void handleSaveTag(tag.id)}
                      class="cursor-pointer rounded bg-green px-2 py-1 text-[0.6875rem] font-semibold text-on-accent"
                    >
                      Save
                    </button>
                    <button
                      type="button"
                      onclick={() => (editingTagId = null)}
                      class="cursor-pointer p-1 text-subtext-0 hover:text-text"
                    >
                      <X class="size-3.5" />
                    </button>
                  </div>
                {:else}
                  <div class="flex items-center gap-2">
                    <span class="font-medium text-text">{tag.name}</span>
                    <span class="rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] text-subtext-0">
                      {tag.candidate_count}
                    </span>
                  </div>
                  <div class="flex items-center gap-1.5">
                    <button
                      type="button"
                      onclick={() => {
                        editingTagId = tag.id;
                        editingTagName = tag.name;
                      }}
                      class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-text"
                      title="Rename tag"
                    >
                      <Pencil class="size-3.5" />
                    </button>
                    {#if confirmDeleteTagId === tag.id}
                      <button
                        type="button"
                        onclick={() => {
                          confirmDeleteTagId = null;
                          void ats.deleteTag(tag.id);
                        }}
                        class="cursor-pointer rounded bg-red px-2 py-0.5 text-[0.6875rem] font-semibold text-on-accent"
                      >
                        Confirm
                      </button>
                      <button
                        type="button"
                        onclick={() => (confirmDeleteTagId = null)}
                        class="cursor-pointer text-[0.6875rem] text-subtext-0 hover:text-text"
                      >
                        Cancel
                      </button>
                    {:else}
                      <button
                        type="button"
                        onclick={() => (confirmDeleteTagId = tag.id)}
                        class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-red"
                        title="Delete tag"
                      >
                        <Trash2 class="size-3.5" />
                      </button>
                    {/if}
                  </div>
                {/if}
              </div>
            {/each}
          </div>
        </div>
      </div>
    </section>

    <!-- About Section -->
    <section class="rounded-lg border border-surface-0 bg-mantle p-4">
      <div class="flex items-start gap-2.5">
        <Info class="mt-0.5 size-4 shrink-0 text-blue" />
        <div class="flex-1">
          <div class="flex items-center justify-between gap-2">
            <h2 class="text-sm font-semibold text-text">About LocalATS</h2>
            <div class="flex items-center gap-2">
              <span class="rounded bg-surface-0 px-2 py-0.5 text-[0.6875rem] font-semibold text-blue">
                v{APP_VERSION}
              </span>
              <button
                type="button"
                disabled={checkingUpdates}
                onclick={() => void handleCheckUpdates()}
                class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1 text-[0.6875rem] font-medium text-text transition hover:bg-surface-0 disabled:opacity-50"
              >
                <RefreshCw class={`size-3 ${checkingUpdates ? "animate-spin" : ""}`} />
                <span>{checkingUpdates ? "Checking..." : "Check for Updates"}</span>
              </button>
            </div>
          </div>
          <p class="mt-0.5 text-xs text-subtext-0">
            Local-first applicant tracking system for recruiting agencies.
          </p>

          {#if updateError}
            <div class="mt-3 rounded-md border border-red/40 bg-red/10 px-3 py-2 text-xs text-red">
              Could not check for updates: {updateError}
            </div>
          {:else if updateResult?.status === "update_available"}
            <div class="mt-3 flex items-center justify-between gap-3 rounded-md border border-green/40 bg-green/10 px-3 py-2 text-xs text-green">
              <span>
                Update available: <strong>v{updateResult.latestVersion}</strong>
              </span>
              <a
                href={updateResult.releaseUrl}
                target="_blank"
                rel="noopener noreferrer"
                class="inline-flex items-center gap-1 font-semibold underline hover:brightness-110"
              >
                <span>Download Release</span>
                <ExternalLink class="size-3" />
              </a>
            </div>
          {:else if updateResult?.status === "up_to_date"}
            <div class="mt-3 rounded-md border border-surface-1 bg-base px-3 py-2 text-xs text-subtext-0">
              You're up to date (v{updateResult.currentVersion}).
            </div>
          {:else if updateResult?.status === "no_releases"}
            <div class="mt-3 flex items-center justify-between gap-3 rounded-md border border-surface-1 bg-base px-3 py-2 text-xs text-subtext-0">
              <span>No published GitHub releases found yet.</span>
              <a
                href={updateResult.releaseUrl}
                target="_blank"
                rel="noopener noreferrer"
                class="inline-flex items-center gap-1 font-medium text-blue hover:underline"
              >
                <span>Releases</span>
                <ExternalLink class="size-3" />
              </a>
            </div>
          {/if}

          <dl class="mt-3 grid grid-cols-1 gap-2 rounded-md border border-surface-0 bg-base px-3.5 py-3 text-xs sm:grid-cols-2">
            <div>
              <dt class="text-[0.6875rem] text-overlay-0">Runtime</dt>
              <dd class="mt-0.5 font-medium text-text">
                {isTauri ? "Tauri Desktop" : "Web Server"}
              </dd>
            </div>
            <div>
              <dt class="text-[0.6875rem] text-overlay-0">Storage &amp; Search</dt>
              <dd class="mt-0.5 font-medium text-text">SQLite + FTS5 (Local)</dd>
            </div>
          </dl>
        </div>
      </div>
    </section>
  </div>
</div>
