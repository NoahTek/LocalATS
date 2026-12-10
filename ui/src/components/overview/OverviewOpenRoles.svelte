<script lang="ts">
  import { ArrowRight, BriefcaseBusiness, Info } from "@lucide/svelte";
  import type { CandidateBoardCard, Job, PipelineStage, StageType } from "../../lib/api";
  import { employmentLabel, formatSalary } from "../../lib/format";
  import { ats } from "../../lib/state.svelte";

  export interface JobSummary {
    job: Job;
    clientName: string;
    stages: PipelineStage[];
    cards: CandidateBoardCard[];
    activeCount: number;
    hiredCount: number;
  }

  interface Props {
    jobSummaries: JobSummary[];
    loadingBoards: boolean;
    stageDotClass: Record<StageType, string>;
  }

  let { jobSummaries, loadingBoards, stageDotClass }: Props = $props();

  function stageCount(cards: CandidateBoardCard[], stageId: number): number {
    let count = 0;
    for (const c of cards) {
      if (c.stage_id === stageId) count += 1;
    }
    return count;
  }
</script>

<section class="flex flex-col gap-3 xl:col-span-2" aria-label="Open roles">
  <div class="flex items-center justify-between">
    <h2 class="text-xs font-semibold tracking-wider text-overlay-0 uppercase">
      Open Roles &amp; Pipeline
    </h2>
    {#if loadingBoards}
      <span class="text-[0.6875rem] text-overlay-0">Refreshing...</span>
    {/if}
  </div>

  {#if jobSummaries.length === 0}
    <div class="flex flex-col items-center justify-center rounded-lg border border-dashed border-surface-1 bg-mantle px-6 py-12 text-center">
      <BriefcaseBusiness class="mb-2 size-7 text-overlay-0" />
      <div class="text-sm font-semibold text-text">No open roles yet</div>
      <p class="mt-1 max-w-sm text-xs text-subtext-0">
        Create a client and open a job to start tracking candidates across pipeline stages.
      </p>
      <button
        type="button"
        onclick={() => (ats.currentTab = "clients")}
        class="mt-4 inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110"
      >
        <span>Go to Clients &amp; Jobs</span>
        <ArrowRight class="size-3.5" />
      </button>
    </div>
  {:else}
    <div class="flex flex-col gap-2.5">
      {#each jobSummaries as summary (summary.job.id)}
        <div class="rounded-lg border border-surface-0 bg-mantle p-3.5 transition hover:border-surface-1">
          <div class="flex items-start justify-between gap-3">
            <button
              type="button"
              onclick={() => void ats.jumpToBoard(summary.job.client_id, summary.job.id)}
              class="min-w-0 flex-1 cursor-pointer text-left"
            >
              <div class="flex flex-wrap items-center gap-2">
                <span class="truncate text-sm font-semibold text-text hover:text-blue">
                  {summary.job.title}
                </span>
                <span class="rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] font-medium text-subtext-0">
                  {summary.clientName}
                </span>
              </div>
              <div class="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-[0.6875rem] text-subtext-0">
                <span>{employmentLabel(summary.job.employment_type)}</span>
                {#if summary.job.location}
                  <span>· {summary.job.location}</span>
                {/if}
                <span>
                  · {formatSalary(summary.job.salary_min, summary.job.salary_max, summary.job.currency)}
                </span>
              </div>
            </button>

            <div class="flex shrink-0 items-center gap-1.5">
              <span class="rounded-full bg-surface-0 px-2 py-0.5 text-[0.6875rem] font-semibold text-blue">
                {summary.activeCount} active
              </span>
              {#if summary.hiredCount > 0}
                <span class="rounded-full bg-green/15 px-2 py-0.5 text-[0.6875rem] font-semibold text-green">
                  {summary.hiredCount} hired
                </span>
              {/if}
              <button
                type="button"
                onclick={() => void ats.openJobTab(summary.job.id, { focus: true, expand: true })}
                class="cursor-pointer rounded p-1 text-overlay-0 transition hover:bg-surface-0 hover:text-text"
                title="Inspect job"
                aria-label={`Inspect ${summary.job.title}`}
              >
                <Info class="size-3.5" />
              </button>
            </div>
          </div>

          {#if summary.stages.length > 0}
            <div class="mt-3 flex flex-wrap gap-1.5">
              {#each summary.stages.filter((s) => s.stage_type !== "rejected") as stage (stage.id)}
                {@const count = stageCount(summary.cards, stage.id)}
                <button
                  type="button"
                  onclick={() =>
                    void ats.jumpToBoard(summary.job.client_id, summary.job.id, undefined, stage.id)}
                  class={`inline-flex cursor-pointer items-center gap-1.5 rounded border px-2 py-0.5 text-[0.6875rem] transition ${
                    count > 0
                      ? "border-surface-1 bg-base text-text hover:border-blue/60"
                      : "border-surface-0 bg-base/50 text-overlay-0 hover:text-subtext-0"
                  }`}
                >
                  <span
                    class={`size-1.5 rounded-full ${stageDotClass[stage.stage_type] ?? "bg-overlay-0"}`}
                  ></span>
                  <span>{stage.name}</span>
                  <span class="font-semibold">{count}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</section>
