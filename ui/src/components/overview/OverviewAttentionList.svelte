<script lang="ts">
  import { Clock } from "@lucide/svelte";
  import type { CandidateBoardCard, Job, PipelineStage, StageType } from "../../lib/api";
  import { ats } from "../../lib/state.svelte";

  export interface AttentionItem {
    card: CandidateBoardCard;
    job: Job;
    clientName: string;
    stage: PipelineStage | undefined;
  }

  interface Props {
    items: AttentionItem[];
    stageDotClass: Record<StageType, string>;
  }

  let { items, stageDotClass }: Props = $props();
</script>

<section class="flex flex-col gap-2.5" aria-label="Candidates needing attention">
  <div class="flex items-center justify-between">
    <h2 class="text-xs font-semibold tracking-wider text-overlay-0 uppercase">
      Needs Attention
    </h2>
    <span class="text-[0.6875rem] text-overlay-0">Longest in stage</span>
  </div>

  {#if items.length === 0}
    <div class="rounded-lg border border-surface-0 bg-mantle p-4 text-xs text-subtext-0">
      No active candidates in open job pipelines yet.
    </div>
  {:else}
    <div class="flex flex-col divide-y divide-surface-0 rounded-lg border border-surface-0 bg-mantle">
      {#each items as item (item.card.application_id)}
        <button
          type="button"
          onclick={() =>
            void ats.selectCandidate(item.card.candidate_profile_id, {
              expand: true,
            })}
          class="flex cursor-pointer items-center justify-between gap-2.5 px-3.5 py-2.5 text-left transition hover:bg-surface-0/50"
        >
          <div class="min-w-0 flex-1">
            <div class="truncate text-xs font-semibold text-text">
              {item.card.full_name}
            </div>
            <div class="mt-0.5 truncate text-[0.6875rem] text-subtext-0">
              {item.job.title} · {item.clientName}
            </div>
          </div>
          <div class="flex shrink-0 flex-col items-end gap-1">
            {#if item.stage}
              <span class="inline-flex items-center gap-1 rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] font-medium text-text">
                <span
                  class={`size-1.5 rounded-full ${stageDotClass[item.stage.stage_type] ?? "bg-overlay-0"}`}
                ></span>
                {item.stage.name}
              </span>
            {/if}
            <span class="inline-flex items-center gap-1 text-[0.625rem] text-overlay-0">
              <Clock class="size-2.5" />
              {item.card.days_in_stage}d in stage
            </span>
          </div>
        </button>
      {/each}
    </div>
  {/if}
</section>
