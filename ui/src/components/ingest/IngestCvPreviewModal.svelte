<script lang="ts">
  import { Loader2, RotateCw, X } from "@lucide/svelte";
  import { formatParseMethod } from "../../lib/format";
  import type { EditablePreviewItem } from "../../lib/state.svelte";
  import { renderMarkdownHtml } from "../../lib/utils/markdown";
  import Modal from "../Modal.svelte";
  import Select from "../Select.svelte";

  interface Props {
    item: EditablePreviewItem;
    ocrEngine: string;
    reparsingId: string | null;
    onClose: () => void;
    onOcrEngineChange: (engine: string) => void;
    onReparse: () => void;
  }

  let {
    item,
    ocrEngine,
    reparsingId,
    onClose,
    onOcrEngineChange,
    onReparse,
  }: Props = $props();

  let cvViewMode = $state<"markdown" | "raw">("markdown");

  const viewingItemHtml = $derived(
    item.raw_text ? renderMarkdownHtml(item.raw_text) : ""
  );
</script>

<Modal
  {onClose}
  ariaLabelledBy="ingest-cv-preview-modal-title"
  class="flex max-h-[85vh] max-w-3xl flex-col"
  zClass="z-[55]"
>
  <div class="flex flex-wrap items-center justify-between gap-2 border-b border-surface-0 px-4 py-3">
    <div class="min-w-0">
      <h3 id="ingest-cv-preview-modal-title" class="truncate text-sm font-bold text-text">{item.file_name}</h3>
      <p class="text-[0.6875rem] text-subtext-0">
        {item.first_name} {item.last_name} • {item.email || "No email"} • {item.phone || "No phone"} • Parsed with: <span class="font-semibold text-text">{formatParseMethod(item.parse_method)}</span>
      </p>
    </div>
    <div class="flex items-center gap-2">
      <div class="inline-flex rounded border border-surface-1 bg-base p-0.5 text-[0.6875rem]">
        <button
          type="button"
          onclick={() => (cvViewMode = "markdown")}
          class="cursor-pointer rounded px-2 py-0.5 font-semibold transition-colors {cvViewMode === 'markdown'
            ? 'bg-surface-1 text-text'
            : 'text-subtext-0 hover:text-text'}"
        >
          Markdown
        </button>
        <button
          type="button"
          onclick={() => (cvViewMode = "raw")}
          class="cursor-pointer rounded px-2 py-0.5 font-semibold transition-colors {cvViewMode === 'raw'
            ? 'bg-surface-1 text-text'
            : 'text-subtext-0 hover:text-text'}"
        >
          Raw
        </button>
      </div>
      <Select
        ariaLabel="OCR model"
        class="w-32"
        value={ocrEngine}
        onchange={onOcrEngineChange}
        options={[
          { value: "ocria-nano", label: "OCRia-nano" },
          { value: "tesseract", label: "Tesseract" },
          { value: "indra-ocr", label: "Indra OCR" },
          { value: "off", label: "Digital only" },
        ]}
      />
      <button
        type="button"
        disabled={reparsingId !== null}
        onclick={onReparse}
        class="inline-flex cursor-pointer items-center gap-1 rounded border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-semibold text-text hover:bg-surface-1 disabled:opacity-50"
      >
        {#if reparsingId === item.id}
          <Loader2 class="size-3 animate-spin text-blue" />
          <span>Re-parsing...</span>
        {:else}
          <RotateCw class="size-3" />
          <span>Re-parse</span>
        {/if}
      </button>
      <button
        type="button"
        onclick={onClose}
        class="cursor-pointer rounded p-1 text-overlay-0 hover:bg-surface-0 hover:text-text"
        aria-label="Close CV preview"
      >
        <X class="size-4" />
      </button>
    </div>
  </div>

  <div class="flex-1 overflow-y-auto p-4">
    {#if cvViewMode === "markdown"}
      <div class="cv-markdown rounded-lg border border-surface-0 bg-base p-4 text-xs leading-relaxed text-subtext-1 select-text">
        {@html viewingItemHtml}
      </div>
    {:else}
      <pre class="whitespace-pre-wrap break-words rounded-lg border border-surface-0 bg-base p-4 font-mono text-xs leading-relaxed text-text">{item.raw_text}</pre>
    {/if}
  </div>
</Modal>
