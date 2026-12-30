<script lang="ts">
  import { untrack } from "svelte";
  import { BriefcaseBusiness, FileText, Plus, Upload, X } from "@lucide/svelte";
  import { isTauri, type EmploymentType, type JobStatus } from "../lib/api";
  import { formatError, formatSize } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import {
    JD_ACCEPT,
    isAllowedJdFileName,
    pickJdPathsTauri,
  } from "../lib/utils/jobAttachments";
  import Modal from "./Modal.svelte";
  import Select from "./Select.svelte";
  import PipelineStageEditor, { type EditableStage } from "./PipelineStageEditor.svelte";

  let clientIdStr = $state("");
  let title = $state("");
  let department = $state("");
  let location = $state("");
  let employmentType = $state<EmploymentType>("full_time");
  let status = $state<JobStatus>("open");
  let salaryMin = $state("");
  let salaryMax = $state("");
  let currency = $state("INR");
  let feePercentage = $state("");
  let saveFeeAsDefault = $state(false);
  let description = $state("");
  let customizePipeline = $state(false);
  let customStages = $state<EditableStage[]>([]);
  let savePipelineAsClientDefault = $state(false);
  let queuedFiles = $state<File[]>([]);
  let queuedPaths = $state<string[]>([]);
  let isDragging = $state(false);
  let fileError = $state<string | null>(null);
  let fileInputEl = $state<HTMLInputElement | null>(null);
  let saving = $state(false);

  const editingJob = $derived(ats.jobModal?.job ?? null);
  const hasQueuedFiles = $derived(isTauri ? queuedPaths.length > 0 : queuedFiles.length > 0);

  function initCustomStages(cid: string) {
    const client = ats.clients.find((c) => c.id === cid);
    if (client?.default_pipeline_stages && client.default_pipeline_stages.length > 0) {
      customStages = client.default_pipeline_stages.map((s) => ({
        name: s.name,
        stage_type: s.stage_type,
      }));
    } else {
      customStages = [
        { name: "Screening", stage_type: "screening" },
        { name: "Interview", stage_type: "interview" },
        { name: "Shortlisted", stage_type: "shortlisted" },
        { name: "Offer", stage_type: "offer" },
      ];
    }
  }

  let prevModal: typeof ats.jobModal = null;

  $effect(() => {
    const modal = ats.jobModal;
    if (!modal) {
      prevModal = null;
      return;
    }
    if (modal === prevModal) return;
    prevModal = modal;

    untrack(() => {
      queuedFiles = [];
      queuedPaths = [];
      isDragging = false;
      fileError = null;
      const j = modal.job;
      if (j) {
        clientIdStr = String(j.client_id);
        title = j.title;
        department = j.department ?? "";
        location = j.location ?? "";
        employmentType = j.employment_type || "full_time";
        status = j.status;
        salaryMin = j.salary_min !== null ? String(j.salary_min) : "";
        salaryMax = j.salary_max !== null ? String(j.salary_max) : "";
        currency = j.currency || "INR";
        feePercentage =
          j.fee_percentage !== null && j.fee_percentage !== undefined ? String(j.fee_percentage) : "";
        saveFeeAsDefault = false;
        description = j.description ?? "";
        customizePipeline = false;
      } else {
        const defaultCid = modal.defaultClientId ?? ats.selectedClientId ?? ats.clients[0]?.id ?? "";
        clientIdStr = defaultCid;
        title = "";
        department = "";
        location = "";
        employmentType = "full_time";
        status = "open";
        salaryMin = "";
        salaryMax = "";
        currency = "INR";
        feePercentage = "";
        saveFeeAsDefault = false;
        description = "";
        customizePipeline = false;
        savePipelineAsClientDefault = false;
        initCustomStages(defaultCid);
      }
    });
  });

  function parseOptionalNumber(raw: string): number | null {
    const trimmed = String(raw ?? "").trim();
    if (!trimmed) return null;
    const n = Number(trimmed);
    return Number.isFinite(n) ? n : null;
  }

  function getBaseName(filePath: string): string {
    return filePath.split(/[\\/]/).pop() ?? filePath;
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
    fileError =
      skipped > 0
        ? `Skipped ${skipped} unsupported file${skipped === 1 ? "" : "s"} (PDF, DOCX, DOC, TXT, MD, images).`
        : null;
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
    fileError =
      skipped > 0
        ? `Skipped ${skipped} unsupported file${skipped === 1 ? "" : "s"} (PDF, DOCX, DOC, TXT, MD, images).`
        : null;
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

  function close() {
    ats.closeJobModal();
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    const targetClientId = clientIdStr || ats.selectedClientId || ats.clients[0]?.id;
    if (!targetClientId || !title.trim()) return;
    saving = true;
    try {
      const basePayload = {
        client_id: targetClientId,
        title: title.trim(),
        department: department.trim() || null,
        location: location.trim() || null,
        employment_type: employmentType,
        status,
        salary_min: parseOptionalNumber(salaryMin),
        salary_max: parseOptionalNumber(salaryMax),
        currency: currency.trim() || "INR",
        fee_percentage: parseOptionalNumber(feePercentage),
        save_fee_as_client_default: saveFeeAsDefault,
        description: description.trim() || null,
      };
      const savedJob = editingJob
        ? await ats.updateJob(editingJob.id, basePayload)
        : await ats.createJob({
            ...basePayload,
            ...(customizePipeline
              ? {
                  pipeline_stages: customStages.map((s) => ({
                    name: s.name.trim() || s.stage_type,
                    stage_type: s.stage_type,
                  })),
                  save_as_client_default: savePipelineAsClientDefault,
                }
              : {}),
          });

      if (savedJob && hasQueuedFiles) {
        if (isTauri) {
          await ats.attachJobFilePaths(savedJob.id, queuedPaths);
        } else {
          await ats.uploadJobAttachmentFiles(savedJob.id, queuedFiles);
        }
      }
      ats.closeJobModal();
    } catch {
      // Error notice is displayed by store action
    } finally {
      saving = false;
    }
  }
</script>

{#if ats.jobModal}
  <Modal
    onClose={close}
    ariaLabel={editingJob ? "Edit Job Requisition" : "New Job Requisition"}
    class="max-w-lg"
  >
    <form
      onsubmit={submit}
      class="flex max-h-[90vh] flex-col overflow-hidden"
    >
      <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
        <h2 class="inline-flex items-center gap-2 text-sm font-bold text-text">
          <BriefcaseBusiness class="size-4 text-green" />
          <span>{editingJob ? "Edit Job Requisition" : "New Job Requisition"}</span>
        </h2>
        <button
          type="button"
          onclick={close}
          class="cursor-pointer rounded p-1 text-overlay-0 hover:text-text"
          aria-label="Close"
        >
          <X class="size-4" />
        </button>
      </div>

      <div class="grid flex-1 grid-cols-2 gap-3 overflow-y-auto p-5 text-xs">
        <div class="col-span-2">
          <label for="job-client" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Client account
          </label>
          <Select
            id="job-client"
            bind:value={clientIdStr}
            options={ats.clients.map((c) => ({ value: String(c.id), label: c.name }))}
          />
        </div>
        <div class="col-span-2">
          <label for="job-title" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Job title *
          </label>
          <input
            id="job-title"
            required
            bind:value={title}
            placeholder="Job title *"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="job-department" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Department
          </label>
          <input
            id="job-department"
            bind:value={department}
            placeholder="Department"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="job-location" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Location
          </label>
          <input
            id="job-location"
            bind:value={location}
            placeholder="Location (e.g. Remote, Bengaluru)"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="job-employment-type" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Employment type
          </label>
          <Select
            id="job-employment-type"
            bind:value={employmentType}
            options={[
              { value: "full_time", label: "Full-time" },
              { value: "contract", label: "Contract" },
              { value: "part_time", label: "Part-time" },
              { value: "internship", label: "Internship" },
            ]}
          />
        </div>
        <div>
          <label for="job-status" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Job status
          </label>
          <Select
            id="job-status"
            bind:value={status}
            options={[
              { value: "open", label: "Open" },
              { value: "draft", label: "Draft" },
              { value: "closed", label: "Closed" },
              { value: "archived", label: "Archived" },
            ]}
          />
        </div>
        <div>
          <label for="job-salary-min" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Min salary
          </label>
          <input
            id="job-salary-min"
            type="number"
            bind:value={salaryMin}
            placeholder="Min salary"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="job-salary-max" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Max salary
          </label>
          <input
            id="job-salary-max"
            type="number"
            bind:value={salaryMax}
            placeholder="Max salary"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="job-currency" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Currency
          </label>
          <input
            id="job-currency"
            bind:value={currency}
            placeholder="Currency (e.g. INR, USD)"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="job-fee-percentage" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Fee %
          </label>
          <input
            id="job-fee-percentage"
            type="number"
            step="0.5"
            min="0"
            max="100"
            bind:value={feePercentage}
            placeholder="Fee % (overrides client default)"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <label class="col-span-2 flex cursor-pointer items-center gap-2 text-subtext-1 select-none">
          <input
            type="checkbox"
            bind:checked={saveFeeAsDefault}
            class="h-3.5 w-3.5 rounded border-surface-1 bg-base text-blue focus:ring-0"
          />
          <span>Save fee % as client default</span>
        </label>
        <div class="col-span-2">
          <label for="job-description" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Description
          </label>
          <textarea
            id="job-description"
            rows="3"
            bind:value={description}
            placeholder="Role description / requirements..."
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          ></textarea>
        </div>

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
                class="inline-flex cursor-pointer items-center gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium text-blue hover:bg-surface-0"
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
                  <div
                    class="flex items-center gap-2 rounded bg-surface-0/60 px-2 py-1 text-text"
                  >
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
                  <div
                    class="flex items-center gap-2 rounded bg-surface-0/60 px-2 py-1 text-text"
                  >
                    <FileText class="size-3.5 shrink-0 text-blue" />
                    <span class="min-w-0 flex-1 truncate" title={file.name}>
                      {file.name}
                    </span>
                    {#if file.size > 0}
                      <span class="shrink-0 text-[11px] text-overlay-0">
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
            <p role="alert" class="text-[11px] text-red">{fileError}</p>
          {/if}
        </div>

        {#if !editingJob}
          <div class="col-span-2 border-t border-surface-0 pt-2">
            <label class="flex cursor-pointer items-center gap-2 text-subtext-1 select-none">
              <input
                type="checkbox"
                bind:checked={customizePipeline}
                onchange={() => {
                  if (customizePipeline) initCustomStages(clientIdStr);
                }}
                class="h-3.5 w-3.5 rounded border-surface-1 bg-base text-blue focus:ring-0"
              />
              <span>Customize pipeline stages</span>
            </label>
            {#if customizePipeline}
              <div class="mt-2">
                <PipelineStageEditor
                  bind:stages={customStages}
                  bind:saveAsClientDefault={savePipelineAsClientDefault}
                  clientName={ats.clients.find((c) => c.id === clientIdStr)?.name ?? null}
                />
              </div>
            {/if}
          </div>
        {/if}
      </div>

      <div class="flex justify-end gap-2.5 border-t border-surface-0 bg-base px-5 py-3">
        <button
          type="button"
          onclick={close}
          class="cursor-pointer rounded-md bg-surface-0 px-3.5 py-1.5 text-xs font-semibold text-text hover:bg-surface-1"
        >
          Cancel
        </button>
        <button
          type="submit"
          disabled={saving || !title.trim()}
          class="cursor-pointer rounded-md bg-green px-4 py-1.5 text-xs font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
        >
          {saving ? "Saving..." : editingJob ? "Save Job" : "Create Job"}
        </button>
      </div>
    </form>
  </Modal>
{/if}
