<script lang="ts">
  import { ArrowRight, FolderUp, X } from "@lucide/svelte";
  import { api, type CommitResumeItem, type Job } from "../lib/api";
  import { formatError } from "../lib/format";
  import { ats, type EditablePreviewItem } from "../lib/state.svelte";
  import Modal from "./Modal.svelte";
  import Select from "./Select.svelte";
  import IngestBatchList from "./ingest/IngestBatchList.svelte";
  import IngestCvPreviewModal from "./ingest/IngestCvPreviewModal.svelte";

  let source = $state("bulk_sourcing");
  let customSource = $state("");
  let selectedClientId = $state<string>("all");
  let selectedJobId = $state<string>("");
  let clientJobs = $state<Job[]>([]);
  let loadingJobs = $state(false);
  let jobsError = $state<string | null>(null);
  let committing = $state(false);
  let viewingItemId = $state<string | null>(null);
  let reparsingId = $state<string | null>(null);
  let rowOcrEngine = $state<Record<string, string>>({});

  const modal = $derived(ats.reviewModal);
  const items = $derived(modal?.items ?? []);
  const viewingItem = $derived(
    viewingItemId ? items.find((i) => i.id === viewingItemId) ?? null : null
  );
  const selectedCount = $derived(items.filter((i) => i.selected && i.status !== "error").length);

  $effect(() => {
    if (!ats.reviewModal) return;
    source = "bulk_sourcing";
    customSource = "";
    selectedClientId = "all";
    selectedJobId = "";
    void loadJobs("all");
  });

  async function loadJobs(clientFilter: string) {
    loadingJobs = true;
    jobsError = null;
    try {
      const cid = clientFilter === "all" ? null : Number(clientFilter);
      clientJobs = await api.listJobs(cid);
    } catch (err) {
      clientJobs = [];
      jobsError = `Failed to load jobs: ${formatError(err)}`;
    } finally {
      loadingJobs = false;
    }
  }

  function toggleAll(checked: boolean) {
    if (!ats.reviewModal) return;
    ats.reviewModal.items = ats.reviewModal.items.map((item) =>
      item.status === "error" ? item : { ...item, selected: checked }
    );
  }

  function removeRow(id: string) {
    if (!ats.reviewModal) return;
    if (viewingItemId === id) viewingItemId = null;
    ats.reviewModal.items = ats.reviewModal.items.filter((i) => i.id !== id);
  }

  function getRowEngine(id: string): string {
    return rowOcrEngine[id] ?? "indra-ocr";
  }

  async function reparseRow(item: EditablePreviewItem, engine?: string) {
    if (!ats.reviewModal || reparsingId) return;
    const chosen = engine ?? getRowEngine(item.id);
    rowOcrEngine = { ...rowOcrEngine, [item.id]: chosen };
    reparsingId = item.id;
    try {
      const updated = await api.reparseStagedResume(item.staged_path, item.file_name, chosen);
      ats.reviewModal.items = ats.reviewModal.items.map((row) =>
        row.id === item.id
          ? {
              ...updated,
              id: item.id,
              email: updated.email ?? "",
              phone: updated.phone ?? "",
              current_title: updated.current_title ?? "",
              selected: updated.status === "ready" || updated.status === "missing_email",
              update_if_duplicate: row.update_if_duplicate,
            }
          : row
      );
      ats.showNotice("success", `Re-parsed ${item.file_name} with ${chosen}.`);
    } catch (e) {
      ats.showNotice("error", `Re-parse failed for ${item.file_name}: ${String(e)}`);
    } finally {
      reparsingId = null;
    }
  }

  async function confirmIngest() {
    if (!ats.reviewModal) return;
    const toCommit: CommitResumeItem[] = ats.reviewModal.items
      .filter((i) => i.selected && i.status !== "error")
      .map((i) => ({
        staged_path: i.staged_path,
        file_name: i.file_name,
        first_name: i.first_name.trim() || "Candidate",
        last_name: i.last_name.trim(),
        email: i.email?.trim() || null,
        phone: i.phone?.trim() || null,
        linkedin_url: i.linkedin_url?.trim() || null,
        current_title: i.current_title?.trim() || null,
        current_company: i.current_company?.trim() || null,
        location: i.location?.trim() || null,
        highest_education: i.highest_education?.trim() || null,
        educations: i.educations ?? [],
        experiences: i.experiences ?? [],
        total_experience_years: i.total_experience_years ?? null,
        additional_links: i.additional_links ?? [],
        certifications: i.certifications ?? [],
        languages: i.languages ?? [],
        tags: i.tags.trim() || null,
        update_if_duplicate: i.update_if_duplicate,
        raw_text: i.raw_text || null,
        parse_method: i.parse_method || null,
      }));

    if (toCommit.length === 0) {
      ats.showNotice("info", "Select at least one candidate to ingest.");
      return;
    }

    committing = true;
    try {
      const targetJob = selectedJobId ? Number(selectedJobId) : null;
      const customLabel = source === "__custom__" ? customSource.trim() : "";
      const resolvedSource =
        source === "__custom__" ? customLabel || "bulk_sourcing" : source;
      await ats.commitReviewedIngest(toCommit, resolvedSource, targetJob);
      if (customLabel && !ats.reviewModal) {
        const lower = customLabel.toLowerCase();
        const exists = ats.sources.some(
          (s) => s.label.toLowerCase() === lower || s.key.toLowerCase() === lower
        );
        if (!exists) {
          await ats.createSource(customLabel);
        }
      }
    } finally {
      committing = false;
    }
  }
</script>

{#if modal}
  <Modal
    onClose={() => (ats.reviewModal = null)}
    ariaLabel="Bulk CV Ingest Review"
    class="flex max-h-[90vh] max-w-6xl flex-col"
    closeOnEscape={!viewingItem}
  >
    <!-- Header -->
    <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
      <div>
        <h2 class="inline-flex items-center gap-2 text-sm font-bold text-text">
          <FolderUp class="size-4 text-blue" />
          <span>Review Parsed Resumes ({items.length})</span>
        </h2>
        <p class="text-xs text-subtext-0">
          Verify or fix extracted fields before saving to Talent Pool.
        </p>
      </div>
      <button
        type="button"
        onclick={() => (ats.reviewModal = null)}
        class="cursor-pointer rounded p-1 text-overlay-0 hover:text-text"
        aria-label="Close"
      >
        <X class="size-4" />
      </button>
    </div>

    <!-- Batch Options -->
    <div class="grid grid-cols-1 gap-3 border-b border-surface-0 bg-base/50 px-5 py-3 text-xs md:grid-cols-3">
      <div class="flex flex-col gap-1">
        <span class="text-[0.6875rem] font-semibold text-subtext-0">Source Channel</span>
        <Select
          ariaLabel="Source Channel"
          bind:value={source}
          options={[
            ...ats.sources.map((s) => ({ value: s.key, label: s.label })),
            { value: "__custom__", label: "Custom..." },
          ]}
        />
        {#if source === "__custom__"}
          <input
            type="text"
            bind:value={customSource}
            placeholder="e.g. indeed, referral..."
            class="mt-1 rounded border border-surface-1 bg-base px-2.5 py-1 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        {/if}
      </div>

      <div class="flex flex-col gap-1">
        <span class="text-[0.6875rem] font-semibold text-subtext-0">Optional: Filter Client</span>
        <Select
          ariaLabel="Filter Client"
          searchable={ats.clients.length > 6}
          value={selectedClientId}
          onchange={(val) => {
            selectedClientId = val;
            selectedJobId = "";
            void loadJobs(selectedClientId);
          }}
          options={[
            { value: "all", label: "All Clients" },
            ...ats.clients.map((client) => ({ value: String(client.id), label: client.name })),
          ]}
        />
      </div>

      <div class="flex flex-col gap-1">
        <span class="text-[0.6875rem] font-semibold text-subtext-0">Optional: Auto-Submit to Job</span>
        <Select
          ariaLabel="Auto-Submit to Job"
          searchable={clientJobs.length > 6}
          bind:value={selectedJobId}
          options={[
            {
              value: "",
              label: loadingJobs
                ? "Loading jobs..."
                : "Talent Pool only (no job submission)",
            },
            ...clientJobs.map((job) => {
              const cl = ats.clients.find((c) => c.id === job.client_id);
              return {
                value: String(job.id),
                label: cl ? `${cl.name} — ${job.title}` : job.title,
              };
            }),
          ]}
        />
        {#if jobsError}
          <p class="text-[0.6875rem] text-red">{jobsError}</p>
        {/if}
      </div>
    </div>

    <IngestBatchList
      {items}
      parseErrorCount={modal.errors.length}
      {reparsingId}
      onToggleAll={toggleAll}
      onViewItem={(id) => (viewingItemId = id)}
      onRemoveRow={removeRow}
    />

    <!-- Footer -->
    <div class="flex items-center justify-between border-t border-surface-0 bg-base px-5 py-3">
      <span class="text-[0.6875rem] text-overlay-0">
        Tip: You can disable this review step in Talent Pool ("Skip review") for instant batch drops.
      </span>
      <div class="flex items-center gap-2.5">
        <button
          type="button"
          onclick={() => ats.dismissPendingReview()}
          class="cursor-pointer rounded-md bg-surface-0 px-3.5 py-1.5 text-xs font-semibold text-text hover:bg-surface-1"
        >
          Cancel
        </button>
        <button
          type="button"
          disabled={committing || selectedCount === 0}
          onclick={() => void confirmIngest()}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-4 py-1.5 text-xs font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
        >
          <span>{committing ? "Ingesting..." : `Ingest Selected (${selectedCount})`}</span>
          <ArrowRight class="size-3.5" />
        </button>
      </div>
    </div>
  </Modal>
{/if}

{#if viewingItem}
  <IngestCvPreviewModal
    item={viewingItem}
    ocrEngine={getRowEngine(viewingItem.id)}
    {reparsingId}
    onClose={() => (viewingItemId = null)}
    onOcrEngineChange={(val) => {
      rowOcrEngine = { ...rowOcrEngine, [viewingItem.id]: val };
    }}
    onReparse={() => void reparseRow(viewingItem)}
  />
{/if}
