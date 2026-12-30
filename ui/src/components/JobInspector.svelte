<script lang="ts">
  import { onMount } from "svelte";
  import {
    ArrowRight,
    BriefcaseBusiness,
    Building2,
    Download,
    ExternalLink,
    FileText,
    Loader2,
    Paperclip,
    Pencil,
    Plus,
    SlidersHorizontal,
    Trash2,
  } from "@lucide/svelte";
  import { isTauri, type StageType, type StorageLocation } from "../lib/api";
  import {
    employmentLabel,
    formatDate,
    formatError,
    formatSalary,
    formatSize,
    jobStatusBadgeClass,
  } from "../lib/format";
  import { ats, syncStore } from "../lib/state.svelte";
  import { JD_ACCEPT, pickJdPathsTauri } from "../lib/utils/jobAttachments";
  import InspectorFooter, { type InspectorOverflowItem } from "./InspectorFooter.svelte";
  import NotesLog from "./NotesLog.svelte";
  import EditPipelineModal from "./pipeline/EditPipelineModal.svelte";

  const STAGE_BORDER: Record<StageType, string> = {
    applied: "border-overlay-0/60",
    screening: "border-sky/60",
    interview: "border-yellow/60",
    shortlisted: "border-mauve/60",
    offer: "border-peach/60",
    hired: "border-green/60",
    rejected: "border-red/60",
  };

  const LOCATION_BADGES: Record<StorageLocation, { label: string; className: string }[]> = {
    local: [{ label: "Local", className: "border border-blue/30 bg-blue/15 text-blue" }],
    server: [{ label: "Server", className: "border border-mauve/30 bg-mauve/15 text-mauve" }],
    both: [
      { label: "Local", className: "border border-blue/30 bg-blue/15 text-blue" },
      { label: "Server", className: "border border-mauve/30 bg-mauve/15 text-mauve" },
    ],
    pending: [{ label: "Pending", className: "border border-yellow/30 bg-yellow/15 text-yellow" }],
  };

  let confirmDeleteAttachmentId = $state<string | null>(null);
  let uploadingAttachments = $state(false);
  let showEditPipeline = $state(false);
  let attachmentInputEl = $state<HTMLInputElement | null>(null);

  const job = $derived(ats.inspectedJob);
  const parentClient = $derived(
    job ? (ats.clients.find((c) => c.id === job.client_id) ?? null) : null
  );
  const board = $derived(job ? (ats.jobBoardsCache[job.id] ?? null) : null);
  const notes = $derived(job ? (ats.jobNotesCache[job.id] ?? []) : []);
  const attachments = $derived(job ? (ats.jobAttachmentsCache[job.id] ?? []) : []);
  const attachmentLocations = $derived.by(() => {
    const map = new Map<string, StorageLocation>();
    for (const item of syncStore.storageItems) {
      if (item.kind === "job_attachment") map.set(item.id, item.location);
    }
    return map;
  });

  onMount(() => {
    if (syncStore.storageItems.length === 0 && !syncStore.loadingStorage) {
      void syncStore.loadStorage();
    }
  });

  const jobOverflowItems = $derived.by((): InspectorOverflowItem[] => {
    if (!job) return [];
    return [
      {
        label: "Delete",
        icon: "delete",
        danger: true,
        onClick: () => void ats.deleteJob(job.id),
      },
    ];
  });

  $effect(() => {
    void ats.inspectedJobId;
    confirmDeleteAttachmentId = null;
  });

  async function handleAttachClick() {
    if (!job || uploadingAttachments) return;
    if (isTauri) {
      try {
        const paths = await pickJdPathsTauri();
        if (paths.length === 0) return;
        uploadingAttachments = true;
        try {
          await ats.attachJobFilePaths(job.id, paths);
        } finally {
          uploadingAttachments = false;
        }
      } catch (e) {
        ats.showNotice("error", `Could not open file picker: ${formatError(e)}`);
      }
      return;
    }

    if (attachmentInputEl) {
      attachmentInputEl.value = "";
      attachmentInputEl.click();
    }
  }

  async function handleAttachmentInputChange(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const files = Array.from(input.files ?? []);
    input.value = "";
    if (!job || files.length === 0) return;
    uploadingAttachments = true;
    try {
      await ats.uploadJobAttachmentFiles(job.id, files);
    } finally {
      uploadingAttachments = false;
    }
  }
</script>

{#if !job}
  <div class="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
    <div class="flex h-10 w-10 items-center justify-center rounded-full bg-surface-0 text-green">
      <BriefcaseBusiness class="size-5" />
    </div>
    <h2 class="text-sm font-semibold text-text">No Job Selected</h2>
    <p class="text-xs leading-relaxed text-overlay-0">
      Click any job requisition in Clients & Jobs to inspect its details, pipeline stages, and notes.
    </p>
  </div>
{:else}
  <!-- Job Header -->
  <div class="border-b border-surface-0 bg-base p-4">
    <div class="min-w-0">
      <div class="flex flex-wrap items-center gap-1.5">
        <h2 class="truncate text-base font-bold text-rosewater">{job.title}</h2>
        <span
          class={`rounded px-1.5 py-0.5 text-[0.625rem] font-semibold uppercase ${jobStatusBadgeClass(
            job.status
          )}`}
        >
          {job.status}
        </span>
      </div>
      {#if parentClient}
        <button
          type="button"
          onclick={() => void ats.openClientTab(parentClient.id, { focus: true })}
          class="mt-0.5 inline-flex cursor-pointer items-center gap-1 text-xs text-blue hover:underline"
        >
          <Building2 class="size-3" />
          <span>{parentClient.name}</span>
        </button>
      {/if}
    </div>
  </div>

  <!-- Job Body -->
  <div class="flex-1 overflow-y-auto p-4">
    <div class="flex flex-col gap-4">
        <!-- Role Details -->
        <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
          <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Requisition Details
          </div>
          <dl class="space-y-1.5">
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Department</dt>
              <dd class="text-subtext-1">{job.department ?? "General"}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Location</dt>
              <dd class="text-subtext-1">{job.location ?? "Remote"}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Type</dt>
              <dd class="text-subtext-1">{employmentLabel(job.employment_type)}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Compensation</dt>
              <dd class="font-semibold text-green">
                {formatSalary(job.salary_min, job.salary_max, job.currency)}
              </dd>
            </div>
            {#if job.fee_percentage !== null && job.fee_percentage !== undefined}
              <div class="flex items-center justify-between gap-2">
                <dt class="text-overlay-0">Placement Fee</dt>
                <dd class="font-semibold text-green">{job.fee_percentage}%</dd>
              </div>
            {/if}
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Created</dt>
              <dd class="text-subtext-0">{formatDate(job.created_at)}</dd>
            </div>
          </dl>
        </div>

      <!-- Description -->
      {#if job.description}
        <div class="rounded-lg border border-surface-0 bg-base p-3">
          <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Description
          </div>
          <p class="whitespace-pre-wrap [overflow-wrap:anywhere] text-xs leading-relaxed text-subtext-1">
            {job.description}
          </p>
        </div>
      {/if}

      <!-- Job Description Attachments -->
      <div class="rounded-lg border border-surface-0 bg-base p-3">
        <input
          bind:this={attachmentInputEl}
          type="file"
          multiple
          accept={JD_ACCEPT}
          class="hidden"
          onchange={(e) => void handleAttachmentInputChange(e)}
        />

        {#if attachments.length === 0}
          <div class="flex items-center justify-between gap-2">
            <div class="flex min-w-0 items-center gap-2">
              <Paperclip class="size-3.5 shrink-0 text-overlay-0" />
              <span class="truncate text-xs text-overlay-0">
                {uploadingAttachments ? "Attaching file(s)..." : "No JD file attached"}
              </span>
            </div>
            <button
              type="button"
              disabled={uploadingAttachments}
              onclick={() => void handleAttachClick()}
              class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded border border-surface-1 bg-mantle px-2 py-1 text-[0.6875rem] font-medium text-subtext-1 transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-60"
            >
              {#if uploadingAttachments}
                <Loader2 class="size-3 animate-spin" />
                <span>Attaching...</span>
              {:else}
                <Paperclip class="size-3" />
                <span>Attach File</span>
              {/if}
            </button>
          </div>
        {:else}
          <div class="mb-2 flex items-center justify-between gap-2">
            <span class="text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
              JD Files ({attachments.length})
            </span>
            <button
              type="button"
              disabled={uploadingAttachments}
              onclick={() => void handleAttachClick()}
              class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded border border-surface-0 bg-mantle px-2 py-0.5 text-[0.6875rem] font-medium text-subtext-1 transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-60"
            >
              {#if uploadingAttachments}
                <Loader2 class="size-3 animate-spin" />
                <span>Uploading...</span>
              {:else}
                <Plus class="size-3" />
                <span>Add File</span>
              {/if}
            </button>
          </div>

          <div class="space-y-1.5">
            {#each attachments as att (att.id)}
              {@const meta = [formatSize(att.file_size), formatDate(att.uploaded_at)]
                .filter(Boolean)
                .join(" · ")}
              {@const location = attachmentLocations.get(att.id)}
              {@const badges = location ? LOCATION_BADGES[location] : []}
              <div
                class="flex items-center justify-between gap-2 rounded-md border border-surface-0 bg-mantle/60 px-2.5 py-1.5"
              >
                <div class="flex min-w-0 items-center gap-2">
                  <FileText class="size-3.5 shrink-0 text-blue" />
                  <div class="min-w-0">
                    <div class="flex items-center gap-1.5">
                      <span
                        class="truncate text-xs font-medium text-text"
                        title={att.file_name}
                      >
                        {att.file_name}
                      </span>
                      {#each badges as badge (badge.label)}
                        <span
                          class={`shrink-0 rounded px-1.5 py-0.5 text-[0.5625rem] font-semibold tracking-wide uppercase ${badge.className}`}
                          title={`Storage: ${badge.label}`}
                        >
                          {badge.label}
                        </span>
                      {/each}
                    </div>
                    {#if meta}
                      <div class="truncate text-[0.6875rem] text-overlay-0">{meta}</div>
                    {/if}
                  </div>
                </div>

                <div class="flex shrink-0 items-center gap-1">
                  <button
                    type="button"
                    onclick={() => void ats.openJobAttachment(att)}
                    class="inline-flex cursor-pointer items-center justify-center rounded p-1 text-overlay-1 transition hover:bg-surface-0 hover:text-blue"
                    title="Open file"
                    aria-label={`Open ${att.file_name}`}
                  >
                    <ExternalLink class="size-3.5" />
                  </button>
                  {#if !isTauri}
                    <button
                      type="button"
                      onclick={() => void ats.downloadJobAttachment(att)}
                      class="inline-flex cursor-pointer items-center justify-center rounded p-1 text-overlay-1 transition hover:bg-surface-0 hover:text-blue"
                      title="Download file"
                      aria-label={`Download ${att.file_name}`}
                    >
                      <Download class="size-3.5" />
                    </button>
                  {/if}
                  {#if confirmDeleteAttachmentId === att.id}
                    <button
                      type="button"
                      onclick={async () => {
                        await ats.deleteJobAttachment(job.id, att.id);
                        confirmDeleteAttachmentId = null;
                      }}
                      class="inline-flex cursor-pointer items-center gap-1 rounded bg-red px-1.5 py-0.5 text-[0.625rem] font-bold text-on-accent transition hover:brightness-110"
                      title="Confirm delete"
                      aria-label={`Confirm delete ${att.file_name}`}
                    >
                      <Trash2 class="size-3" />
                      <span>Confirm?</span>
                    </button>
                  {:else}
                    <button
                      type="button"
                      onclick={() => (confirmDeleteAttachmentId = att.id)}
                      class="inline-flex cursor-pointer items-center justify-center rounded p-1 text-overlay-1 transition hover:bg-red/15 hover:text-red"
                      title="Delete attachment"
                      aria-label={`Delete ${att.file_name}`}
                    >
                      <Trash2 class="size-3.5" />
                    </button>
                  {/if}
                </div>
              </div>
            {/each}
          </div>
        {/if}
      </div>

      <!-- Pipeline Snapshot -->
      {#if board}
        <div>
          <div class="mb-1.5 flex items-center justify-between">
            <span class="text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Active Pipeline ({board.cards.length})
            </span>
            <button
              type="button"
              onclick={() => (showEditPipeline = true)}
              class="flex cursor-pointer items-center gap-1 rounded border border-surface-0 bg-base px-2 py-0.5 text-[0.6875rem] text-subtext-1 hover:border-surface-1 hover:text-text"
            >
              <SlidersHorizontal class="h-3 w-3" />
              Edit
            </button>
          </div>
          {#if board.stages.length > 0}
            <div class="mb-2.5 flex flex-wrap gap-1.5">
              {#each board.stages as stage (stage.id)}
                {@const count = board.cards.filter((c) => c.stage_id === stage.id).length}
                <span class="rounded border {STAGE_BORDER[stage.stage_type] ?? 'border-surface-0'} bg-base px-2 py-0.5 text-[0.6875rem] text-subtext-1">
                  {stage.name}: <strong class="text-blue">{count}</strong>
                </span>
              {/each}
            </div>
          {/if}
          {#if board.cards.length === 0}
            <p class="text-xs text-overlay-0">No active candidates in this pipeline yet.</p>
          {:else}
            <div class="space-y-1.5">
              {#each board.cards as card (card.application_id)}
                {@const stageName =
                  board.stages.find((s) => s.id === card.stage_id)?.name ?? "Active"}
                <button
                  type="button"
                  onclick={() => void ats.openCandidateTab(card.candidate_profile_id, { focus: true })}
                  class="flex w-full cursor-pointer items-center justify-between gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-left text-xs transition hover:border-blue/60"
                >
                  <div class="min-w-0">
                    <div class="truncate font-semibold text-rosewater">{card.full_name}</div>
                    <div class="truncate text-[0.6875rem] text-overlay-0">
                      {card.current_title ?? card.current_company ?? "Candidate"}
                    </div>
                  </div>
                  <span class="shrink-0 rounded bg-surface-0 px-2 py-0.5 text-[0.625rem] font-semibold text-blue">
                    {stageName}
                  </span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}

      <!-- Timestamped Job Notes -->
      <NotesLog
        title="Job Notes"
        placeholder="Add hiring manager feedback, intake notes, compensation flexibility..."
        entityKey={job.id}
        {notes}
        enablePinning={true}
        onAdd={(content, _appId, pinned) => ats.addJobNote(job.id, content, pinned)}
        onUpdate={(noteId, content, _appId, pinned) => ats.updateJobNote(job.id, noteId, content, pinned)}
        onDelete={(noteId) => ats.deleteJobNote(job.id, noteId)}
      />
    </div>
  </div>
{/if}

{#if job}
  <!-- Job Footer Actions -->
  <InspectorFooter
    entityKey={job.id}
    overflowItems={jobOverflowItems}
    moreAriaLabel="More job actions"
  >
    <button
      type="button"
      onclick={() => void ats.jumpToBoard(job.client_id, job.id)}
      class="inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md bg-green px-3 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110 @[460px]:flex-none @[460px]:px-3.5"
    >
      <span>Board</span>
      <ArrowRight class="size-3.5" />
    </button>

    <button
      type="button"
      onclick={() => ats.openJobModal({ job })}
      class="inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-3 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue @[460px]:flex-none @[460px]:px-3.5"
    >
      <Pencil class="size-3.5" />
      <span>Edit</span>
    </button>
  </InspectorFooter>
{/if}

{#if showEditPipeline && job && board}
  <EditPipelineModal
    {job}
    stages={board.stages}
    cards={board.cards}
    onClose={() => (showEditPipeline = false)}
    onSaved={async () => {
      await ats.openJobTab(job.id);
      if (ats.selectedJobId === job.id) {
        await ats.selectJob(job.id);
      }
    }}
  />
{/if}
