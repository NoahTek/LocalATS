<script lang="ts">
  import { FileText, Plus, Upload, X } from "@lucide/svelte";
  import { isTauri } from "../../lib/api";
  import { formatError, formatSize } from "../../lib/format";
  import {
    JD_ACCEPT,
    isAllowedJdFileName,
    pickJdPathsTauri,
  } from "../../lib/utils/jobAttachments";

  let {
    queuedFiles = $bindable<File[]>([]),
    queuedPaths = $bindable<string[]>([]),
  }: {
    queuedFiles: File[];
    queuedPaths: string[];
  } = $props();

  let isDragging = $state(false);
  let fileError = $state<string | null>(null);
  let fileInputEl = $state<HTMLInputElement | null>(null);

  const hasQueuedFiles = $derived(isTauri ? queuedPaths.length > 0 : queuedFiles.length > 0);

  function getBaseName(filePath: string): string {
    return filePath.split(/[\\/]/).pop() ?? filePath;
  }

  function formatSkippedError(skipped: number): string | null {
    return skipped > 0
      ? `Skipped ${skipped} unsupported file${skipped === 1 ? "" : "s"} (PDF, DOCX, DOC, TXT, MD, images).`
      : null;
  }

  function addWebFiles(files: File[]) {
    if (files.length === 0) return;
    const valid: File[] = [];
    let skipped = 0;
    for (const file of files) {
      if (!isAllowedJdFileName(file.name)) {
        skipped += 1;
        continue;
      }
      const duplicate = queuedFiles.some(
        (existing) =>
          existing.name === file.name &&
          existing.size === file.size &&
          existing.lastModified === file.lastModified
      );
      if (!duplicate) {
        valid.push(file);
      }
    }
    if (valid.length > 0) {
      queuedFiles = [...queuedFiles, ...valid];
    }
    fileError = formatSkippedError(skipped);
  }

  function addTauriPaths(paths: string[]) {
    if (paths.length === 0) return;
    const valid: string[] = [];
    let skipped = 0;
    for (const filePath of paths) {
      if (!isAllowedJdFileName(filePath)) {
        skipped += 1;
        continue;
      }
      if (!queuedPaths.includes(filePath)) {
        valid.push(filePath);
      }
    }
    if (valid.length > 0) {
      queuedPaths = [...queuedPaths, ...valid];
    }
    fileError = formatSkippedError(skipped);
  }

  function removeQueuedFile(index: number) {
    queuedFiles = queuedFiles.filter((_, i) => i !== index);
    if (queuedFiles.length === 0) fileError = null;
  }

  function removeQueuedPath(index: number) {
    queuedPaths = queuedPaths.filter((_, i) => i !== index);
    if (queuedPaths.length === 0) fileError = null;
  }

  async function pickFiles() {
    fileError = null;
    if (isTauri) {
      try {
        const paths = await pickJdPathsTauri();
        if (paths.length === 0) return;
        addTauriPaths(paths);
      } catch (err) {
        fileError = `Could not open file picker: ${formatError(err)}`;
      }
      return;
    }

    if (fileInputEl) {
      fileInputEl.value = "";
      fileInputEl.click();
    }
  }

  function handleFileInputChange(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const files = Array.from(input.files ?? []);
    addWebFiles(files);
    input.value = "";
  }

  // Intentional: Tauri desktop uses path-based attachment via the native dialog
  // because webview HTML5 File drops do not expose filesystem paths.
  function handleDragOver(e: DragEvent) {
    if (isTauri) return;
    e.preventDefault();
    isDragging = true;
  }

  function handleDragLeave(e: DragEvent) {
    if (isTauri) return;
    const current = e.currentTarget as HTMLElement;
    const related = e.relatedTarget as Node | null;
    if (!related || !current.contains(related)) {
      isDragging = false;
    }
  }

  function handleDrop(e: DragEvent) {
    if (isTauri) return;
    e.preventDefault();
    isDragging = false;
    const files = Array.from(e.dataTransfer?.files ?? []);
    addWebFiles(files);
  }
</script>

<div
  class="col-span-2 space-y-1.5"
  role="region"
  aria-label="Job Description File"
  ondragover={handleDragOver}
  ondragleave={handleDragLeave}
  ondrop={handleDrop}
>
  <div class="flex items-center justify-between">
    <span class="font-medium text-subtext-1">
      Job Description File <span class="font-normal text-overlay-0">(optional)</span>
    </span>
    {#if hasQueuedFiles}
      <button
        type="button"
        onclick={pickFiles}
        class="inline-flex cursor-pointer items-center gap-1 rounded px-1.5 py-0.5 text-[0.6875rem] font-medium text-blue hover:bg-surface-0"
      >
        <Plus class="size-3" />
        <span>Add more</span>
      </button>
    {/if}
  </div>

  {#if !isTauri}
    <input
      bind:this={fileInputEl}
      type="file"
      multiple
      accept={JD_ACCEPT}
      onchange={handleFileInputChange}
      class="hidden"
      tabindex="-1"
    />
  {/if}

  {#if !hasQueuedFiles}
    <button
      type="button"
      onclick={pickFiles}
      class="flex w-full cursor-pointer items-center justify-center gap-2 rounded border border-dashed px-3 py-2.5 text-subtext-1 transition-colors {isDragging
        ? 'border-blue bg-blue/10 text-text'
        : 'border-surface-1 bg-base hover:border-blue hover:text-text'}"
    >
      <Upload class="size-3.5 shrink-0 text-overlay-0" />
      <span>Attach JD file (PDF, DOCX, DOC, TXT, MD, images)</span>
    </button>
  {:else}
    <div
      class="space-y-1 rounded border p-1.5 transition-colors {isDragging
        ? 'border-dashed border-blue bg-blue/10'
        : 'border-surface-1 bg-base'}"
    >
      {#if isTauri}
        {#each queuedPaths as filePath, idx (filePath)}
          <div class="flex items-center gap-2 rounded bg-surface-0/60 px-2 py-1 text-text">
            <FileText class="size-3.5 shrink-0 text-blue" />
            <span class="min-w-0 flex-1 truncate" title={filePath}>
              {getBaseName(filePath)}
            </span>
            <button
              type="button"
              onclick={() => removeQueuedPath(idx)}
              class="cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-1 hover:text-red"
              aria-label={`Remove ${getBaseName(filePath)}`}
            >
              <X class="size-3" />
            </button>
          </div>
        {/each}
      {:else}
        {#each queuedFiles as file, idx (`${file.name}-${file.size}-${file.lastModified}`)}
          <div class="flex items-center gap-2 rounded bg-surface-0/60 px-2 py-1 text-text">
            <FileText class="size-3.5 shrink-0 text-blue" />
            <span class="min-w-0 flex-1 truncate" title={file.name}>
              {file.name}
            </span>
            {#if file.size > 0}
              <span class="shrink-0 text-[0.6875rem] text-overlay-0">
                {formatSize(file.size)}
              </span>
            {/if}
            <button
              type="button"
              onclick={() => removeQueuedFile(idx)}
              class="cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-1 hover:text-red"
              aria-label={`Remove ${file.name}`}
            >
              <X class="size-3" />
            </button>
          </div>
        {/each}
      {/if}
    </div>
  {/if}

  {#if fileError}
    <p role="alert" class="text-[0.6875rem] text-red">{fileError}</p>
  {/if}
</div>
