<script lang="ts">
  import { Building2, FileUp, UserPlus } from "@lucide/svelte";
  import {
    api,
    type CandidatePoolEntry,
    type Job,
    type JobBoardData,
    type StageType,
  } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import OverviewAttentionList, { type AttentionItem } from "./overview/OverviewAttentionList.svelte";
  import OverviewKpiStrip from "./overview/OverviewKpiStrip.svelte";
  import OverviewOpenRoles, { type JobSummary } from "./overview/OverviewOpenRoles.svelte";
  import OverviewRecentTalent from "./overview/OverviewRecentTalent.svelte";
  import OverviewUpcomingEvents from "./overview/OverviewUpcomingEvents.svelte";

  const stageDotClass: Record<StageType, string> = {
    applied: "bg-overlay-0",
    screening: "bg-sky",
    interview: "bg-yellow",
    shortlisted: "bg-mauve",
    offer: "bg-peach",
    hired: "bg-green",
    rejected: "bg-red",
  };

  let allJobs = $state<Job[]>([]);
  let boardsByJobId = $state<Record<number, JobBoardData>>({});
  let overviewTalent = $state<CandidatePoolEntry[]>([]);
  let hasOverviewTalent = $state(false);
  let loadingBoards = $state(false);
  let loadError = $state<string | null>(null);
  let overviewReqId = 0;

  const clientNameMap = $derived(
    new Map(ats.clients.map((c) => [c.id, c.name]))
  );

  const openJobs = $derived(allJobs.filter((j) => j.status === "open"));
  const draftJobsCount = $derived(
    allJobs.filter((j) => j.status === "draft").length
  );

  const jobSummaries = $derived<JobSummary[]>(
    openJobs.map((job) => {
      const board = boardsByJobId[job.id];
      const stages = board?.stages ?? [];
      const cards = board?.cards ?? [];
      const terminalIds = new Set(
        stages
          .filter((s) => s.stage_type === "hired" || s.stage_type === "rejected")
          .map((s) => s.id)
      );
      const hiredIds = new Set(
        stages.filter((s) => s.stage_type === "hired").map((s) => s.id)
      );
      const activeCount = cards.filter((c) => !terminalIds.has(c.stage_id)).length;
      const hiredCount = cards.filter((c) => hiredIds.has(c.stage_id)).length;
      return {
        job,
        clientName: clientNameMap.get(job.client_id) ?? "Client",
        stages,
        cards,
        activeCount,
        hiredCount,
      };
    })
  );

  const totalActivePipeline = $derived(
    jobSummaries.reduce((sum, s) => sum + s.activeCount, 0)
  );

  const talentSource = $derived(hasOverviewTalent ? overviewTalent : ats.talentPool);

  const unsubmittedCount = $derived(
    talentSource.filter((c) => c.submission_count === 0).length
  );

  const attentionItems = $derived<AttentionItem[]>(
    (() => {
      const items: AttentionItem[] = [];
      for (const summary of jobSummaries) {
        const stageMap = new Map(summary.stages.map((s) => [s.id, s]));
        for (const card of summary.cards) {
          const stage = stageMap.get(card.stage_id);
          if (
            stage &&
            stage.stage_type !== "hired" &&
            stage.stage_type !== "rejected"
          ) {
            items.push({
              card,
              job: summary.job,
              clientName: summary.clientName,
              stage,
            });
          }
        }
      }
      items.sort((a, b) => b.card.days_in_stage - a.card.days_in_stage);
      return items.slice(0, 6);
    })()
  );

  const recentTalent = $derived(
    [...talentSource]
      .sort(
        (a, b) =>
          new Date(b.created_at).getTime() - new Date(a.created_at).getTime()
      )
      .slice(0, 6)
  );

  async function loadOverviewData() {
    const reqId = ++overviewReqId;
    loadingBoards = true;
    loadError = null;
    try {
      const [overview, pool] = await Promise.all([
        api.getOverviewData(),
        api.queryTalentPool("", null, 1000, "active").catch(() => null),
      ]);
      if (reqId !== overviewReqId) return;
      allJobs = overview.jobs;
      boardsByJobId = overview.boards;
      if (pool !== null) {
        overviewTalent = pool;
        hasOverviewTalent = true;
      }
    } catch (e) {
      if (reqId !== overviewReqId) return;
      loadError = e instanceof Error ? e.message : String(e);
    } finally {
      if (reqId === overviewReqId) {
        loadingBoards = false;
      }
    }
  }

  $effect(() => {
    void ats.clients;
    void ats.jobs;
    void ats.boardCards;
    void ats.talentPool;
    void ats.allJobsCache;
    void ats.jobBoardsCache;
    void loadOverviewData();
  });
</script>

<main class="flex flex-1 flex-col overflow-y-auto bg-base">
  <!-- Header -->
  <div class="flex flex-wrap items-center justify-between gap-3 border-b border-surface-0 bg-mantle px-6 py-4">
    <div>
      <h1 class="text-base font-bold text-text">Overview</h1>
      <p class="mt-0.5 text-xs text-subtext-0">
        {openJobs.length} open {openJobs.length === 1 ? "role" : "roles"} ·
        {ats.clients.length} {ats.clients.length === 1 ? "client" : "clients"} ·
        {talentSource.length} candidates in pool
      </p>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <button
        type="button"
        disabled={ats.ingesting}
        onclick={() => void ats.openResumeDialog()}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
      >
        <FileUp class="size-3.5" />
        <span>{ats.ingesting ? "Ingesting..." : "Ingest CVs"}</span>
      </button>
      <button
        type="button"
        onclick={() => ats.openCandidateModal()}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-1"
      >
        <UserPlus class="size-3.5" />
        <span>Add Candidate</span>
      </button>
      <button
        type="button"
        onclick={() => (ats.currentTab = "clients")}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-1"
      >
        <Building2 class="size-3.5" />
        <span>Clients &amp; Jobs</span>
      </button>
    </div>
  </div>

  <div class="flex flex-col gap-5 p-6">
    {#if loadError}
      <div class="rounded-lg border border-red/40 bg-red/10 px-4 py-2.5 text-xs text-red">
        Failed to load overview metrics: {loadError}
      </div>
    {/if}

    <OverviewKpiStrip
      openJobsCount={openJobs.length}
      {draftJobsCount}
      totalJobsCount={allJobs.length}
      {totalActivePipeline}
      totalCandidatesCount={talentSource.length}
      {unsubmittedCount}
    />

    <div class="grid grid-cols-1 gap-5 xl:grid-cols-3">
      <OverviewOpenRoles {jobSummaries} {loadingBoards} {stageDotClass} />

      <div class="flex flex-col gap-5">
        <OverviewUpcomingEvents />
        <OverviewAttentionList items={attentionItems} {stageDotClass} />
        <OverviewRecentTalent candidates={recentTalent} />
      </div>
    </div>
  </div>
</main>
