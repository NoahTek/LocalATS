<script lang="ts">
  import type { CandidatePoolEntry } from "../../lib/api";
  import { formatDate } from "../../lib/format";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    candidates: CandidatePoolEntry[];
  }

  let { candidates }: Props = $props();
</script>

<section class="flex flex-col gap-2.5" aria-label="Recent talent pool additions">
  <div class="flex items-center justify-between">
    <h2 class="text-xs font-semibold tracking-wider text-overlay-0 uppercase">
      Recent Talent
    </h2>
    <button
      type="button"
      onclick={() => (ats.currentTab = "talent_pool")}
      class="cursor-pointer text-[0.6875rem] font-medium text-blue hover:underline"
    >
      View all
    </button>
  </div>

  {#if candidates.length === 0}
    <div class="rounded-lg border border-surface-0 bg-mantle p-4 text-xs text-subtext-0">
      Your Talent Pool is empty. Drop resumes anywhere or click Ingest CVs.
    </div>
  {:else}
    <div class="flex flex-col divide-y divide-surface-0 rounded-lg border border-surface-0 bg-mantle">
      {#each candidates as candidate (candidate.id)}
        <button
          type="button"
          onclick={() => void ats.selectCandidate(candidate.id, { expand: true })}
          class="flex cursor-pointer items-center justify-between gap-2.5 px-3.5 py-2.5 text-left transition hover:bg-surface-0/50"
        >
          <div class="min-w-0 flex-1">
            <div class="truncate text-xs font-semibold text-text">
              {candidate.first_name} {candidate.last_name}
            </div>
            <div class="mt-0.5 truncate text-[0.6875rem] text-subtext-0">
              {#if candidate.current_title || candidate.current_company}
                {[candidate.current_title, candidate.current_company]
                  .filter(Boolean)
                  .join(" @ ")}
              {:else}
                Added {formatDate(candidate.created_at)}
              {/if}
            </div>
          </div>
          <div class="shrink-0">
            {#if candidate.submission_count === 0}
              <span class="rounded bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-medium text-yellow">
                Unsubmitted
              </span>
            {:else}
              <span class="rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] font-medium text-subtext-0">
                {candidate.submission_count} {candidate.submission_count === 1 ? "job" : "jobs"}
              </span>
            {/if}
          </div>
        </button>
      {/each}
    </div>
  {/if}
</section>
