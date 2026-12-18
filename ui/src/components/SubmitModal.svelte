<script lang="ts">
  import { ArrowRight, X } from "@lucide/svelte";
  import { api, type Job } from "../lib/api";
  import { formatError, formatSalary } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import Modal from "./Modal.svelte";

  let selectedClientId = $state<number>(0);
  let selectedJobId = $state<number>(0);
  let clientJobs = $state<Job[]>([]);
  let loadingJobs = $state(false);
  let jobsError = $state<string | null>(null);
  let submitting = $state(false);

  $effect(() => {
    const modal = ats.submitModal;
    if (!modal) return;
    const initialClient = ats.selectedClientId ?? ats.clients[0]?.id ?? 0;
    selectedClientId = initialClient;
    void loadJobsForClient(initialClient, ats.selectedJobId);
  });

  async function loadJobsForClient(clientId: number, preferredJobId: number | null = null) {
    if (!clientId) {
      clientJobs = [];
      selectedJobId = 0;
      jobsError = null;
      loadingJobs = false;
      return;
    }
    loadingJobs = true;
    jobsError = null;
    try {
      const jobs = await api.listJobs(clientId);
      clientJobs = jobs;
      if (preferredJobId && jobs.some((j) => j.id === preferredJobId)) {
        selectedJobId = preferredJobId;
      } else {
        selectedJobId = jobs[0]?.id ?? 0;
      }
    } catch (err) {
      clientJobs = [];
      selectedJobId = 0;
      jobsError = `Failed to load requisitions: ${formatError(err)}`;
    } finally {
      loadingJobs = false;
    }
  }

  async function confirm() {
    if (!ats.submitModal || !selectedJobId) return;
    submitting = true;
    try {
      if (ats.submitModal.candidateIds && ats.submitModal.candidateIds.length > 0) {
        await ats.submitCandidates(ats.submitModal.candidateIds, selectedJobId);
      } else {
        await ats.submitCandidate(ats.submitModal.candidateId, selectedJobId);
      }
    } finally {
      submitting = false;
    }
  }
</script>

{#if ats.submitModal}
  <Modal
    onClose={() => (ats.submitModal = null)}
    ariaLabel="Submit Candidate to Job Requisition"
    class="max-w-lg"
  >
      <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
        <div>
          <h2 class="text-sm font-bold text-text">Submit Candidate to Job Requisition</h2>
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
          <div class="flex flex-wrap gap-2">
            {#each ats.clients as client (client.id)}
              {@const active = client.id === selectedClientId}
              <button
                type="button"
                onclick={() => {
                  selectedClientId = client.id;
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
            <div class="space-y-1.5">
              {#each clientJobs as job (job.id)}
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
          disabled={!selectedJobId || submitting}
          onclick={() => void confirm()}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-green px-4 py-1.5 text-xs font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
        >
          <span>{submitting ? "Submitting..." : "Confirm Submission"}</span>
          <ArrowRight class="size-3.5" />
        </button>
      </div>
  </Modal>
{/if}
