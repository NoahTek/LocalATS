<script lang="ts">
  import { ArrowRight, Search, Star, X } from "@lucide/svelte";
  import { api, type Job } from "../lib/api";
  import { formatError, formatSalary } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import Modal from "./Modal.svelte";

  let selectedClientId = $state<string>("");
  let selectedJobId = $state<string>("");
  let selectedRating = $state<number | null>(null);
  let clientSearch = $state("");
  let jobSearch = $state("");
  let clientJobs = $state<Job[]>([]);
  let loadingJobs = $state(false);
  let jobsError = $state<string | null>(null);
  let submitting = $state(false);
  let loadJobsReqId = 0;

  const filteredClients = $derived.by(() => {
    const q = clientSearch.trim().toLowerCase();
    if (!q) return ats.clients;
    return ats.clients.filter((c) => c.name.toLowerCase().includes(q));
  });

  const filteredJobs = $derived.by(() => {
    const q = jobSearch.trim().toLowerCase();
    if (!q) return clientJobs;
    return clientJobs.filter((j) =>
      [j.title, j.department ?? "", j.location ?? ""].some((field) =>
        field.toLowerCase().includes(q)
      )
    );
  });

  const visibleSelectedJobId = $derived(
    filteredJobs.some((j) => j.id === selectedJobId) ? selectedJobId : ""
  );

  $effect(() => {
    const modal = ats.submitModal;
    if (!modal) return;
    const initialClient = ats.selectedClientId ?? ats.clients[0]?.id ?? "";
    selectedClientId = initialClient;
    selectedRating = null;
    clientSearch = "";
    jobSearch = "";
    void loadJobsForClient(initialClient, ats.selectedJobId);
  });

  async function loadJobsForClient(clientId: string, preferredJobId: string | null = null) {
    const reqId = ++loadJobsReqId;
    if (!clientId) {
      clientJobs = [];
      selectedJobId = "";
      jobsError = null;
      loadingJobs = false;
      return;
    }
    loadingJobs = true;
    jobsError = null;
    try {
      const jobs = await api.listJobs(clientId);
      if (reqId !== loadJobsReqId) return;
      clientJobs = jobs;
      if (preferredJobId && jobs.some((j) => j.id === preferredJobId)) {
        selectedJobId = preferredJobId;
      } else {
        selectedJobId = jobs[0]?.id ?? "";
      }
    } catch (err) {
      if (reqId !== loadJobsReqId) return;
      clientJobs = [];
      selectedJobId = "";
      jobsError = `Failed to load requisitions: ${formatError(err)}`;
    } finally {
      if (reqId === loadJobsReqId) loadingJobs = false;
    }
  }

  async function confirm() {
    if (!ats.submitModal || !visibleSelectedJobId) return;
    submitting = true;
    try {
      if (ats.submitModal.candidateIds && ats.submitModal.candidateIds.length > 0) {
        await ats.submitCandidates(
          ats.submitModal.candidateIds,
          visibleSelectedJobId,
          selectedRating
        );
      } else {
        await ats.submitCandidate(
          ats.submitModal.candidateId,
          visibleSelectedJobId,
          selectedRating
        );
      }
    } finally {
      submitting = false;
    }
  }
</script>

{#if ats.submitModal}
  <Modal
    onClose={() => (ats.submitModal = null)}
    ariaLabelledBy="submit-modal-title"
    class="max-w-lg"
  >
      <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
        <div>
          <h2 id="submit-modal-title" class="text-sm font-bold text-text">Submit Candidate to Job Requisition</h2>
          <p class="text-xs text-subtext-0">Submitting: {ats.submitModal.candidateName}</p>
        </div>
        <button
          type="button"
          onclick={() => (ats.submitModal = null)}
          class="cursor-pointer rounded p-1 text-overlay-0 hover:text-text"
          aria-label="Close"
        >
          <X class="size-4" />
        </button>
      </div>

      <div class="space-y-4 p-5">
        <!-- Client Picker -->
        <div>
          <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-subtext-0 uppercase">
            1. Select Client Company
          </div>
          <div class="relative mb-2">
            <Search class="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-overlay-0" />
            <input
              type="text"
              bind:value={clientSearch}
              onkeydown={(e) => {
                if (e.key === "Escape") {
                  e.stopPropagation();
                  clientSearch = "";
                }
              }}
              placeholder="Search clients..."
              aria-label="Search clients"
              class="w-full rounded-md border border-surface-0 bg-base py-1.5 pr-3 pl-8 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
            />
          </div>
          {#if filteredClients.length === 0}
            <p class="text-xs text-overlay-0">No clients match "{clientSearch.trim()}".</p>
          {:else}
            <div class="flex max-h-28 flex-wrap gap-2 overflow-y-auto pr-1">
              {#each filteredClients as client (client.id)}
                {@const active = client.id === selectedClientId}
                <button
                  type="button"
                  onclick={() => {
                    selectedClientId = client.id;
                    jobSearch = "";
                    void loadJobsForClient(client.id);
                  }}
                  class={`cursor-pointer rounded-md border px-3 py-1.5 text-xs font-semibold transition ${
                    active
                      ? "border-blue bg-blue text-on-accent"
                      : "border-surface-0 bg-base text-text hover:border-surface-1"
                  }`}
                >
                  {client.name}
                </button>
              {/each}
            </div>
          {/if}
        </div>

        <!-- Job Picker -->
        <div>
          <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-subtext-0 uppercase">
            2. Select Open Requisition
          </div>
          {#if loadingJobs}
            <p class="text-xs text-subtext-0">Loading requisitions...</p>
          {:else if jobsError}
            <p class="rounded border border-red/30 bg-red/10 px-2.5 py-2 text-xs text-red">
              {jobsError}
            </p>
          {:else if clientJobs.length === 0}
            <p class="text-xs text-overlay-0">No open requisitions found for this client.</p>
          {:else}
            <div class="relative mb-2">
              <Search class="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-overlay-0" />
              <input
                type="text"
                bind:value={jobSearch}
                onkeydown={(e) => {
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    jobSearch = "";
                  }
                }}
                placeholder="Search requisitions by title, department, or location..."
                aria-label="Search requisitions"
                class="w-full rounded-md border border-surface-0 bg-base py-1.5 pr-3 pl-8 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
              />
            </div>
            {#if filteredJobs.length === 0}
              <p class="text-xs text-overlay-0">No requisitions match "{jobSearch.trim()}".</p>
            {:else}
              <div class="max-h-52 space-y-1.5 overflow-y-auto pr-1">
                {#each filteredJobs as job (job.id)}
                  {@const active = job.id === selectedJobId}
                  <button
                    type="button"
                    onclick={() => (selectedJobId = job.id)}
                    class={`flex w-full cursor-pointer items-center justify-between rounded-md border p-2.5 text-left transition ${
                      active
                        ? "border-green bg-green/10"
                        : "border-surface-0 bg-base hover:border-surface-1"
                    }`}
                  >
                    <div>
                      <div class="text-xs font-semibold text-rosewater">{job.title}</div>
                      <div class="text-[0.6875rem] text-subtext-0">
                        {job.department ?? "General"} • {job.location ?? "Remote"}
                      </div>
                    </div>
                    <span class="text-xs font-semibold text-green">
                      {formatSalary(job.salary_min, job.salary_max, job.currency)}
                    </span>
                  </button>
                {/each}
              </div>
            {/if}
          {/if}
        </div>

        <!-- Optional Rating -->
        <div>
          <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-subtext-0 uppercase">
            3. Initial Rating (Optional)
          </div>
          <div class="flex items-center justify-between rounded-md border border-surface-0 bg-base px-3 py-2">
            <div class="flex items-center gap-1" role="group" aria-label="Initial submission rating">
              {#each [1, 2, 3, 4, 5] as star}
                {@const filled = (selectedRating ?? 0) >= star}
                <button
                  type="button"
                  onclick={() => (selectedRating = selectedRating === star ? null : star)}
                  class="cursor-pointer p-0.5 transition"
                  title={`Rate ${star} star${star === 1 ? "" : "s"}`}
                  aria-label={`Rate ${star} star${star === 1 ? "" : "s"}`}
                  aria-pressed={selectedRating === star}
                >
                  <Star
                    class={`size-4 ${
                      filled ? "fill-yellow text-yellow" : "text-surface-2 hover:text-yellow/70"
                    }`}
                  />
                </button>
              {/each}
              <span class="ml-2 text-xs text-subtext-0">
                {selectedRating === null
                  ? "Unrated"
                  : `${selectedRating} star${selectedRating === 1 ? "" : "s"}`}
              </span>
            </div>
            {#if selectedRating !== null}
              <button
                type="button"
                onclick={() => (selectedRating = null)}
                class="cursor-pointer text-[0.6875rem] font-semibold text-overlay-0 hover:text-text"
              >
                Clear
              </button>
            {/if}
          </div>
        </div>

        <div class="rounded-md border border-surface-0 bg-base p-2.5 text-xs text-blue">
          Candidate will be enrolled in the initial stage of this client's requisition pipeline.
        </div>
      </div>

      <div class="flex justify-end gap-2.5 border-t border-surface-0 bg-base px-5 py-3">
        <button
          type="button"
          onclick={() => (ats.submitModal = null)}
          class="cursor-pointer rounded-md bg-surface-0 px-3.5 py-1.5 text-xs font-semibold text-text hover:bg-surface-1"
        >
          Cancel
        </button>
        <button
          type="button"
          disabled={!visibleSelectedJobId || submitting}
          onclick={() => void confirm()}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-green px-4 py-1.5 text-xs font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
        >
          <span>{submitting ? "Submitting..." : "Confirm Submission"}</span>
          <ArrowRight class="size-3.5" />
        </button>
      </div>
  </Modal>
{/if}
