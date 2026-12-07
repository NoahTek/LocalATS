<script lang="ts">
  import { ArrowRight, Star } from "@lucide/svelte";
  import type { SubmissionDetail } from "../lib/api";
  import { formatDate } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import Select from "./Select.svelte";

  interface Props {
    candidateId: number;
    submissions: SubmissionDetail[];
  }

  let { candidateId, submissions }: Props = $props();

  let confirmDeleteSubmissionId = $state<number | null>(null);

  $effect(() => {
    void candidateId;
    confirmDeleteSubmissionId = null;
  });
</script>

{#if submissions.length === 0}
  <div class="rounded-lg border border-dashed border-surface-0 p-6 text-center text-xs text-overlay-0">
    Candidate has not been submitted to any job requisitions yet.
  </div>
{:else}
  <div class="space-y-2.5">
    {#each submissions as sub (sub.application_id)}
      <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
        <div class="flex items-start justify-between gap-2">
          <div>
            <button
              type="button"
              onclick={() => void ats.openJobTab(sub.job_id, { focus: true })}
              class="cursor-pointer text-left font-semibold text-rosewater hover:underline"
            >
              {sub.job_title}
            </button>
            <div>
              <button
                type="button"
                onclick={() => void ats.openClientTab(sub.client_id, { focus: true })}
                class="cursor-pointer text-left text-subtext-0 hover:text-blue hover:underline"
              >
                {sub.client_name}
              </button>
            </div>
          </div>
          <span class="rounded bg-surface-0 px-2 py-0.5 text-[0.625rem] font-semibold text-blue">
            {sub.stage_name ?? sub.status}
          </span>
        </div>

        <!-- Interactive Rating & Status -->
        <div class="mt-2.5 flex flex-wrap items-center justify-between gap-2 border-t border-surface-0/70 pt-2">
          <div class="flex items-center gap-1" role="group" aria-label="Candidate rating">
            {#each [1, 2, 3, 4, 5] as star}
              {@const filled = (sub.rating ?? 0) >= star}
              <button
                type="button"
                onclick={() =>
                  void ats.updateApplicationRating(
                    sub.application_id,
                    sub.rating === star ? null : star
                  )
                }
                class="cursor-pointer p-0.5 transition"
                title={`Rate ${star} star${star === 1 ? "" : "s"}`}
                aria-label={`Rate ${star} star${star === 1 ? "" : "s"}`}
              >
                <Star
                  class={`size-3.5 ${
                    filled
                      ? "fill-yellow text-yellow"
                      : "text-surface-2 hover:text-yellow/70"
                  }`}
                />
              </button>
            {/each}
          </div>

          <Select
            ariaLabel="Application status"
            class="w-28"
            value={sub.status}
            onchange={(v) => void ats.updateApplicationStatus(sub.application_id, v)}
            options={[
              { value: "active", label: "Active" },
              { value: "hired", label: "Hired" },
              { value: "rejected", label: "Rejected" },
              { value: "withdrawn", label: "Withdrawn" },
            ]}
          />
        </div>

        <div class="mt-2 flex items-center justify-between border-t border-surface-0 pt-2 text-[0.6875rem] text-overlay-0">
          <span>Applied {formatDate(sub.applied_at)}</span>
          <div class="flex items-center gap-3">
            {#if confirmDeleteSubmissionId === sub.application_id}
              <button
                type="button"
                onclick={() => {
                  confirmDeleteSubmissionId = null;
                  void ats.deleteSubmission(sub.application_id, candidateId, sub.job_id);
                }}
                class="cursor-pointer font-semibold text-red hover:underline"
              >
                Confirm Remove
              </button>
              <button
                type="button"
                onclick={() => (confirmDeleteSubmissionId = null)}
                class="cursor-pointer text-subtext-0 hover:text-text"
              >
                Cancel
              </button>
            {:else}
              <button
                type="button"
                onclick={() => (confirmDeleteSubmissionId = sub.application_id)}
                class="cursor-pointer text-subtext-0 hover:text-red"
              >
                Remove
              </button>
            {/if}
            <button
              type="button"
              onclick={() => void ats.jumpToBoard(sub.client_id, sub.job_id, candidateId)}
              class="inline-flex cursor-pointer items-center gap-1 font-semibold text-green hover:underline"
            >
              <span>View on Board</span>
              <ArrowRight class="size-3" />
            </button>
          </div>
        </div>
      </div>
    {/each}
  </div>
{/if}
