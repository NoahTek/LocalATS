<script lang="ts">
  import { ArrowRight, X } from "@lucide/svelte";
  import { api, type Job } from "../lib/api";
  import { ats } from "../lib/state.svelte";

  let selectedClientId = $state<number>(0);
  let selectedJobId = $state<number>(0);
  let clientJobs = $state<Job[]>([]);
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
      return;
    }
    const jobs = await api.listJobs(clientId);
    clientJobs = jobs;
    if (preferredJobId && jobs.some((j) => j.id === preferredJobId)) {
      selectedJobId = preferredJobId;
    } else {
      selectedJobId = jobs[0]?.id ?? 0;
    }
  }

  function formatSalary(job: Job): string {
    const min = job.salary_min;
    const max = job.salary_max;
    const currency = job.currency || "INR";
    if (min === null && max === null) return "Competitive";
    if (currency === "INR") {
      const fmt = (v: number) => `₹${(v / 100000).toFixed(1).replace(/\.0$/, "")}L`;
      if (min !== null && max !== null) return `${fmt(min)} - ${fmt(max)}`;
      return min !== null ? `${fmt(min)}+` : `Up to ${fmt(max!)}`;
    }
    if (min !== null && max !== null) {
      return `${currency} ${min.toLocaleString()} - ${max.toLocaleString()}`;
    }
    return `${currency} ${(min ?? max ?? 0).toLocaleString()}`;
  }

  async function confirm() {
    if (!ats.submitModal || !selectedJobId) return;
    submitting = true;
    try {
      await ats.submitCandidate(ats.submitModal.candidateId, selectedJobId);
    } finally {
      submitting = false;
    }
  }
</script>

{#if ats.submitModal}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
    role="dialog"
    aria-modal="true"
  >
    <div class="w-full max-w-lg overflow-hidden rounded-xl border border-surface-1 bg-mantle shadow-2xl">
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
          <div class="mb-2 text-[11px] font-semibold tracking-wider text-subtext-0 uppercase">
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
          <div class="mb-2 text-[11px] font-semibold tracking-wider text-subtext-0 uppercase">
            2. Select Open Requisition
          </div>
          {#if clientJobs.length === 0}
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
                      ? "border-green bg-surface-0"
                      : "border-surface-0 bg-base hover:border-surface-1"
                  }`}
                >
                  <div>
                    <div class="text-xs font-semibold text-rosewater">{job.title}</div>
                    <div class="text-[11px] text-subtext-0">
                      {job.department ?? "General"} • {job.location ?? "Remote"}
                    </div>
                  </div>
                  <span class="text-xs font-semibold text-green">{formatSalary(job)}</span>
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
    </div>
  </div>
{/if}
