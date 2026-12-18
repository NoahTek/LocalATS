<script lang="ts">
  import { ArrowRight, FileText, FolderUp, Loader2, RotateCw, X } from "@lucide/svelte";
  import { api, type CommitResumeItem, type Job } from "../lib/api";
  import { ats, type EditablePreviewItem } from "../lib/state.svelte";
  import { renderMarkdownHtml } from "../lib/utils/markdown";
  import Modal from "./Modal.svelte";
  import Select from "./Select.svelte";

  let source = $state("bulk_sourcing");
  let customSource = $state("");
  let selectedClientId = $state<string>("all");
  let selectedJobId = $state<string>("");
  let clientJobs = $state<Job[]>([]);
  let committing = $state(false);
  let viewingItemId = $state<string | null>(null);
  let cvViewMode = $state<"markdown" | "raw">("markdown");
  let reparsingId = $state<string | null>(null);
  let rowOcrEngine = $state<Record<string, string>>({});

  const modal = $derived(ats.reviewModal);
  const items = $derived(modal?.items ?? []);
  const viewingItem = $derived(
    viewingItemId ? items.find((i) => i.id === viewingItemId) ?? null : null
  );
  const viewingItemHtml = $derived(
    viewingItem?.raw_text ? renderMarkdownHtml(viewingItem.raw_text) : ""
  );
  const selectedCount = $derived(items.filter((i) => i.selected && i.status !== "error").length);
  const readyCount = $derived(items.filter((i) => i.status === "ready").length);
  const dupCount = $derived(items.filter((i) => i.status === "duplicate").length);
  const missingEmailCount = $derived(items.filter((i) => i.status === "missing_email").length);

  $effect(() => {
    if (!ats.reviewModal) return;
    selectedClientId = "all";
    selectedJobId = "";
    void loadJobs("all");
  });

  async function loadJobs(clientFilter: string) {
    const cid = clientFilter === "all" ? null : Number(clientFilter);
    clientJobs = await api.listJobs(cid);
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

  function formatMethod(method: string): string {
    switch (method) {
      case "ocria-nano":
        return "OCRia-nano";
      case "tesseract":
        return "Tesseract";
      case "indra-ocr":
        return "Indra OCR";
      case "digital":
      case "off":
        return "Digital";
      default:
        return method;
    }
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
      let resolvedSource = source;
      if (source === "__custom__") {
        const trimmed = customSource.trim();
        if (trimmed) {
          const created = await ats.createSource(trimmed);
          resolvedSource = created ? created.key : trimmed;
        } else {
          resolvedSource = "bulk_sourcing";
        }
      }
      await ats.commitReviewedIngest(toCommit, resolvedSource, targetJob);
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
              { value: "", label: "Talent Pool only (no job submission)" },
              ...clientJobs.map((job) => {
                const cl = ats.clients.find((c) => c.id === job.client_id);
                return {
                  value: String(job.id),
                  label: cl ? `${cl.name} — ${job.title}` : job.title,
                };
              }),
            ]}
          />
        </div>
      </div>

      <!-- Summary Counts -->
      <div class="flex flex-wrap items-center justify-between gap-2 border-b border-surface-0 px-5 py-2 text-[0.6875rem]">
        <div class="flex flex-wrap items-center gap-3">
          <span class="font-semibold text-green">{readyCount} Ready</span>
          <span class="font-semibold text-yellow">{dupCount} Duplicate email</span>
          <span class="font-semibold text-peach">{missingEmailCount} Missing email</span>
          {#if modal.errors.length > 0}
            <span class="font-semibold text-red">{modal.errors.length} Parse error(s)</span>
          {/if}
        </div>
        <label class="flex cursor-pointer items-center gap-1.5 text-subtext-1">
          <input
            type="checkbox"
            checked={selectedCount > 0 && selectedCount === items.filter((i) => i.status !== "error").length}
            onchange={(e) => toggleAll((e.currentTarget as HTMLInputElement).checked)}
          />
          Select all valid
        </label>
      </div>

      <!-- Review Table -->
      <div class="flex-1 overflow-auto p-3">
        <div class="min-w-[900px] space-y-2">
          {#each items as item (item.id)}
            {@const isReparsing = reparsingId === item.id}
            <div
              class={`grid grid-cols-[20px_minmax(135px,1.1fr)_minmax(85px,0.85fr)_minmax(85px,0.85fr)_minmax(135px,1.15fr)_minmax(95px,0.85fr)_minmax(90px,0.85fr)_minmax(85px,0.85fr)_64px_24px] items-center gap-2 rounded-lg border p-2 text-xs ${
                item.status === "error"
                  ? "border-red/40 bg-red/10 opacity-75"
                  : item.selected
                    ? "border-surface-1 bg-base"
                    : "border-surface-0 bg-mantle opacity-60"
              }`}
            >
              <input
                type="checkbox"
                disabled={item.status === "error" || isReparsing}
                bind:checked={item.selected}
              />

              <div class="min-w-0">
                <div class="truncate font-medium text-text" title={item.file_name}>
                  {item.file_name}
                </div>
                <div class="mt-0.5 flex items-center gap-1.5 text-[0.625rem] text-overlay-0">
                  <span>{item.raw_text_len} chars</span>
                  {#if item.raw_text_len > 0}
                    <span>•</span>
                    <button
                      type="button"
                      onclick={() => (viewingItemId = item.id)}
                      class="inline-flex cursor-pointer items-center gap-0.5 font-medium text-blue hover:underline"
                      title="View extracted CV text"
                    >
                      <FileText class="size-2.5" />
                      <span>View CV</span>
                    </button>
                  {/if}
                </div>
                {#if item.location || item.highest_education || item.total_experience_years != null}
                  <div class="mt-1 flex flex-wrap items-center gap-1 text-[0.625rem] text-subtext-0">
                    {#if item.location}
                      <span class="rounded bg-surface-0 px-1.5 py-0.5">{item.location}</span>
                    {/if}
                    {#if item.total_experience_years != null}
                      <span class="rounded bg-surface-0 px-1.5 py-0.5">{item.total_experience_years}y exp</span>
                    {/if}
                    {#if item.highest_education}
                      <span class="truncate rounded bg-surface-0 px-1.5 py-0.5" title={item.highest_education}>
                        {item.highest_education}
                      </span>
                    {/if}
                  </div>
                {/if}
                {#if item.audit_flags?.some((f) => f.severity === "warning")}
                  <div class="mt-1 flex flex-wrap items-center gap-1">
                    {#each item.audit_flags.filter((f) => f.severity === "warning") as flag}
                      <span
                        class="rounded bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-medium text-yellow"
                        title={flag.message}
                      >
                        {flag.code.replaceAll("_", " ")}
                      </span>
                    {/each}
                  </div>
                {/if}
              </div>

              {#if item.status === "error"}
                <div class="col-span-6 truncate text-red">
                  {item.error_message ?? "Failed to parse resume"}
                </div>
              {:else}
                <input
                  bind:value={item.first_name}
                  placeholder="First name"
                  class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
                />
                <input
                  bind:value={item.last_name}
                  placeholder="Last name"
                  class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
                />
                <input
                  bind:value={item.email}
                  placeholder="Email (optional)"
                  class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
                />
                <input
                  bind:value={item.phone}
                  placeholder="Phone"
                  class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
                />
                <input
                  bind:value={item.current_title}
                  placeholder="Title"
                  class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
                />
                <input
                  bind:value={item.tags}
                  placeholder="Skills / tags"
                  class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
                />
              {/if}

              <div class="flex flex-col items-end gap-1">
                {#if item.status === "ready"}
                  <span class="rounded bg-green/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-green">
                    Ready
                  </span>
                {:else if item.status === "duplicate"}
                  <span class="rounded bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-yellow">
                    Duplicate
                  </span>
                  <label class="flex cursor-pointer items-center gap-1 text-[0.625rem] text-subtext-0">
                    <input type="checkbox" bind:checked={item.update_if_duplicate} />
                    Update
                  </label>
                {:else if item.status === "missing_email"}
                  <span class="rounded bg-peach/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-peach">
                    No email
                  </span>
                {:else}
                  <span class="rounded bg-red/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-red">
                    Error
                  </span>
                {/if}
              </div>

              <button
                type="button"
                onclick={() => removeRow(item.id)}
                class="flex cursor-pointer items-center justify-center text-overlay-0 hover:text-red"
                title="Remove from batch"
                aria-label="Remove from batch"
              >
                <X class="size-3.5" />
              </button>
            </div>
          {/each}
        </div>
      </div>

      <!-- Footer -->
      <div class="flex items-center justify-between border-t border-surface-0 bg-base px-5 py-3">
        <span class="text-[0.6875rem] text-overlay-0">
          Tip: You can disable this review step in Talent Pool ("Skip review") for instant batch drops.
        </span>
        <div class="flex items-center gap-2.5">
          <button
            type="button"
            onclick={() => (ats.reviewModal = null)}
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
  <Modal
    onClose={() => (viewingItemId = null)}
    ariaLabel="CV Raw Text Preview"
    class="flex max-h-[85vh] max-w-3xl flex-col"
    zClass="z-[55]"
  >
      <div class="flex flex-wrap items-center justify-between gap-2 border-b border-surface-0 px-4 py-3">
        <div class="min-w-0">
          <h3 class="truncate text-sm font-bold text-text">{viewingItem.file_name}</h3>
          <p class="text-[0.6875rem] text-subtext-0">
            {viewingItem.first_name} {viewingItem.last_name} • {viewingItem.email || "No email"} • {viewingItem.phone || "No phone"} • Parsed with: <span class="font-semibold text-text">{formatMethod(viewingItem.parse_method)}</span>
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
            value={getRowEngine(viewingItem.id)}
            onchange={(val) => {
              rowOcrEngine = { ...rowOcrEngine, [viewingItem.id]: val };
            }}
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
            onclick={() => void reparseRow(viewingItem)}
            class="inline-flex cursor-pointer items-center gap-1 rounded border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-semibold text-text hover:bg-surface-1 disabled:opacity-50"
          >
            {#if reparsingId === viewingItem.id}
              <Loader2 class="size-3 animate-spin text-blue" />
              <span>Re-parsing...</span>
            {:else}
              <RotateCw class="size-3" />
              <span>Re-parse</span>
            {/if}
          </button>
          <button
            type="button"
            onclick={() => (viewingItemId = null)}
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
          <pre class="whitespace-pre-wrap break-words rounded-lg border border-surface-0 bg-base p-4 font-mono text-xs leading-relaxed text-text">{viewingItem.raw_text}</pre>
        {/if}
      </div>
  </Modal>
{/if}

<style>
  .cv-markdown :global(h1),
  .cv-markdown :global(h2),
  .cv-markdown :global(h3),
  .cv-markdown :global(h4) {
    color: var(--color-text);
    font-weight: 700;
    line-height: 1.3;
    margin-top: 0.9rem;
    margin-bottom: 0.35rem;
  }

  .cv-markdown :global(h1) {
    font-size: 0.95rem;
    border-bottom: 1px solid var(--color-surface-0);
    padding-bottom: 0.25rem;
  }

  .cv-markdown :global(h2) {
    font-size: 0.85rem;
    border-bottom: 1px solid var(--color-surface-0);
    padding-bottom: 0.2rem;
  }

  .cv-markdown :global(h3) {
    font-size: 0.78rem;
  }

  .cv-markdown :global(h4) {
    font-size: 0.75rem;
    color: var(--color-subtext-0);
  }

  .cv-markdown :global(h1:first-child),
  .cv-markdown :global(h2:first-child),
  .cv-markdown :global(h3:first-child),
  .cv-markdown :global(h4:first-child),
  .cv-markdown :global(p:first-child) {
    margin-top: 0;
  }

  .cv-markdown :global(p) {
    margin: 0.35rem 0;
  }

  .cv-markdown :global(ul),
  .cv-markdown :global(ol) {
    margin: 0.3rem 0 0.45rem;
    padding-left: 1.25rem;
  }

  .cv-markdown :global(ul) {
    list-style-type: disc;
  }

  .cv-markdown :global(ol) {
    list-style-type: decimal;
  }

  .cv-markdown :global(li) {
    margin: 0.15rem 0;
  }

  .cv-markdown :global(li > p) {
    margin: 0.1rem 0;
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
    opacity: 0.85;
  }

  .cv-markdown :global(code) {
    background: var(--color-surface-0);
    color: var(--color-text);
    border-radius: 0.25rem;
    padding: 0.08rem 0.28rem;
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: 0.7rem;
  }

  .cv-markdown :global(pre) {
    background: var(--color-mantle);
    border: 1px solid var(--color-surface-0);
    border-radius: 0.375rem;
    padding: 0.55rem 0.7rem;
    overflow-x: auto;
    margin: 0.45rem 0;
  }

  .cv-markdown :global(pre code) {
    background: transparent;
    padding: 0;
    border-radius: 0;
  }

  .cv-markdown :global(hr) {
    border: 0;
    border-top: 1px solid var(--color-surface-0);
    margin: 0.65rem 0;
  }

  .cv-markdown :global(blockquote) {
    border-left: 2px solid var(--color-surface-2);
    padding-left: 0.65rem;
    margin: 0.4rem 0;
    color: var(--color-subtext-0);
  }

  .cv-markdown :global(table) {
    width: 100%;
    border-collapse: collapse;
    margin: 0.45rem 0;
    font-size: 0.7rem;
  }

  .cv-markdown :global(th),
  .cv-markdown :global(td) {
    border: 1px solid var(--color-surface-0);
    padding: 0.25rem 0.45rem;
    text-align: left;
  }

  .cv-markdown :global(th) {
    background: var(--color-surface-0);
    color: var(--color-text);
    font-weight: 600;
  }
</style>
