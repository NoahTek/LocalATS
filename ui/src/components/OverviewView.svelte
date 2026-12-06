<script lang="ts">
  import {
    ArrowRight,
    BriefcaseBusiness,
    Building2,
    Calendar,
    Clock,
    FileUp,
    Info,
    Kanban,
    UserPlus,
    Users,
  } from "@lucide/svelte";
  import {
    api,
    type CalendarEventItem,
    type CalendarEventType,
    type CandidateBoardCard,
    type Job,
    type JobBoardData,
    type PipelineStage,
    type StageType,
  } from "../lib/api";
  import { employmentLabel, formatDate, formatSalary } from "../lib/format";
  import { ats } from "../lib/state.svelte";

  interface JobSummary {
    job: Job;
    clientName: string;
    stages: PipelineStage[];
    cards: CandidateBoardCard[];
    activeCount: number;
    hiredCount: number;
  }

  interface AttentionItem {
    card: CandidateBoardCard;
    job: Job;
    clientName: string;
    stage: PipelineStage | undefined;
  }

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
  let upcomingEvents = $state<CalendarEventItem[]>([]);
  let loadingBoards = $state(false);
  let loadError = $state<string | null>(null);

  const eventDotClass: Record<CalendarEventType, string> = {
    interview: "bg-yellow",
    follow_up: "bg-sky",
    deadline: "bg-peach",
    other: "bg-mauve",
  };

  function formatEventWhen(ev: CalendarEventItem): string {
    const d = new Date(ev.starts_at);
    const dayStr = new Intl.DateTimeFormat(undefined, {
      weekday: "short",
      month: "short",
      day: "numeric",
    }).format(d);
    if (ev.all_day) return `${dayStr} · All day`;
    const timeStr = new Intl.DateTimeFormat(undefined, {
      hour: "numeric",
      minute: "2-digit",
    }).format(d);
    return `${dayStr} · ${timeStr}`;
  }

  $effect(() => {
    void ats.calendarRefreshTick;
    const now = new Date();
    const start = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 0, 0, 0, 0);
    const end = new Date(start);
    end.setDate(end.getDate() + 7);
    void api
      .listCalendarEvents({
        start: start.toISOString(),
        end: end.toISOString(),
        status: "scheduled",
      })
      .then((list) => {
        upcomingEvents = list.slice(0, 5);
      })
      .catch(() => {
        upcomingEvents = [];
      });
  });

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

  const unsubmittedCount = $derived(
    ats.talentPool.filter((c) => c.submission_count === 0).length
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
    [...ats.talentPool]
      .sort(
        (a, b) =>
          new Date(b.created_at).getTime() - new Date(a.created_at).getTime()
      )
      .slice(0, 6)
  );

  async function loadOverviewData() {
    loadingBoards = true;
    loadError = null;
    try {
      const overview = await api.getOverviewData();
      allJobs = overview.jobs;
      boardsByJobId = overview.boards;
    } catch (e) {
      loadError = e instanceof Error ? e.message : String(e);
    } finally {
      loadingBoards = false;
    }
  }

  $effect(() => {
    void ats.clients.length;
    void ats.jobs.length;
    void ats.boardCards.length;
    void loadOverviewData();
  });

  function stageCount(cards: CandidateBoardCard[], stageId: number): number {
    let count = 0;
    for (const c of cards) {
      if (c.stage_id === stageId) count += 1;
    }
    return count;
  }
</script>

<main class="flex flex-1 flex-col overflow-y-auto bg-base">
  <!-- Header -->
  <div class="flex flex-wrap items-center justify-between gap-3 border-b border-surface-0 bg-mantle px-6 py-4">
    <div>
      <h1 class="text-base font-bold text-text">Overview</h1>
      <p class="mt-0.5 text-xs text-subtext-0">
        {openJobs.length} open {openJobs.length === 1 ? "role" : "roles"} ·
        {ats.clients.length} {ats.clients.length === 1 ? "client" : "clients"} ·
        {ats.talentPool.length} candidates in pool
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
        onclick={() => (ats.showAddCandidateModal = true)}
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

    <!-- KPI Strip -->
    <section class="grid grid-cols-2 gap-3 lg:grid-cols-4" aria-label="Workspace metrics">
      <button
        type="button"
        onclick={() => (ats.currentTab = "clients")}
        class="group flex cursor-pointer flex-col rounded-lg border border-surface-0 bg-mantle p-3.5 text-left transition hover:border-blue/60 hover:bg-surface-0/40"
      >
        <div class="flex items-center justify-between text-[0.6875rem] font-medium text-subtext-0">
          <span>Open Roles</span>
          <BriefcaseBusiness class="size-3.5 text-blue" />
        </div>
        <div class="mt-1.5 text-2xl font-bold text-text">{openJobs.length}</div>
        <div class="mt-1 text-[0.6875rem] text-overlay-0">
          {draftJobsCount > 0 ? `${draftJobsCount} draft` : `${allJobs.length} total jobs`}
        </div>
      </button>

      <button
        type="button"
        onclick={() => (ats.currentTab = "pipeline")}
        class="group flex cursor-pointer flex-col rounded-lg border border-surface-0 bg-mantle p-3.5 text-left transition hover:border-blue/60 hover:bg-surface-0/40"
      >
        <div class="flex items-center justify-between text-[0.6875rem] font-medium text-subtext-0">
          <span>Active Pipeline</span>
          <Kanban class="size-3.5 text-yellow" />
        </div>
        <div class="mt-1.5 text-2xl font-bold text-text">{totalActivePipeline}</div>
        <div class="mt-1 text-[0.6875rem] text-overlay-0">
          Across {openJobs.length} open {openJobs.length === 1 ? "role" : "roles"}
        </div>
      </button>

      <button
        type="button"
        onclick={() => (ats.currentTab = "talent_pool")}
        class="group flex cursor-pointer flex-col rounded-lg border border-surface-0 bg-mantle p-3.5 text-left transition hover:border-blue/60 hover:bg-surface-0/40"
      >
        <div class="flex items-center justify-between text-[0.6875rem] font-medium text-subtext-0">
          <span>Talent Pool</span>
          <Users class="size-3.5 text-green" />
        </div>
        <div class="mt-1.5 text-2xl font-bold text-text">{ats.talentPool.length}</div>
        <div class="mt-1 text-[0.6875rem] text-overlay-0">
          {unsubmittedCount} unsubmitted
        </div>
      </button>

      <button
        type="button"
        onclick={() => (ats.currentTab = "clients")}
        class="group flex cursor-pointer flex-col rounded-lg border border-surface-0 bg-mantle p-3.5 text-left transition hover:border-blue/60 hover:bg-surface-0/40"
      >
        <div class="flex items-center justify-between text-[0.6875rem] font-medium text-subtext-0">
          <span>Clients</span>
          <Building2 class="size-3.5 text-mauve" />
        </div>
        <div class="mt-1.5 text-2xl font-bold text-text">{ats.clients.length}</div>
        <div class="mt-1 text-[0.6875rem] text-overlay-0">Active accounts</div>
      </button>
    </section>

    <!-- Main Two-Column Grid -->
    <div class="grid grid-cols-1 gap-5 xl:grid-cols-3">
      <!-- Left: Open Roles & Stage Breakdown -->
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
                        onclick={() => void ats.jumpToBoard(summary.job.client_id, summary.job.id, undefined, stage.id)}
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

      <!-- Right: Upcoming Events, Needs Attention & Recent Talent -->
      <div class="flex flex-col gap-5">
        <!-- Upcoming Events -->
        <section class="flex flex-col gap-2.5" aria-label="Upcoming events">
          <div class="flex items-center justify-between">
            <h2 class="text-xs font-semibold tracking-wider text-overlay-0 uppercase">
              Upcoming Events
            </h2>
            <button
              type="button"
              onclick={() => ats.selectTab("calendar")}
              class="cursor-pointer text-[0.6875rem] font-medium text-blue hover:underline"
            >
              View calendar
            </button>
          </div>

          {#if upcomingEvents.length === 0}
            <div class="flex items-center justify-between rounded-lg border border-surface-0 bg-mantle p-3.5 text-xs text-subtext-0">
              <span>No events in the next 7 days.</span>
              <button
                type="button"
                onclick={() => ats.openCalendarEventModal()}
                class="inline-flex cursor-pointer items-center gap-1 font-medium text-blue hover:underline"
              >
                <Calendar class="size-3" />
                <span>Schedule</span>
              </button>
            </div>
          {:else}
            <div class="flex flex-col divide-y divide-surface-0 rounded-lg border border-surface-0 bg-mantle">
              {#each upcomingEvents as ev (ev.id)}
                <button
                  type="button"
                  onclick={() => ats.openEventTab(ev, { focus: true })}
                  class="flex cursor-pointer items-center justify-between gap-2.5 px-3.5 py-2.5 text-left transition hover:bg-surface-0/50"
                >
                  <div class="flex min-w-0 flex-1 items-center gap-2.5">
                    <span class={`size-2 shrink-0 rounded-full ${eventDotClass[ev.event_type]}`}></span>
                    <div class="min-w-0 flex-1">
                      <div class="truncate text-xs font-semibold text-text">{ev.title}</div>
                      <div class="mt-0.5 truncate text-[0.6875rem] text-subtext-0">
                        {formatEventWhen(ev)}
                        {#if ev.candidate_name}
                          · {ev.candidate_name}
                        {/if}
                      </div>
                    </div>
                  </div>
                  <ArrowRight class="size-3.5 shrink-0 text-overlay-0" />
                </button>
              {/each}
            </div>
          {/if}
        </section>

        <!-- Needs Attention -->
        <section class="flex flex-col gap-2.5" aria-label="Candidates needing attention">
          <div class="flex items-center justify-between">
            <h2 class="text-xs font-semibold tracking-wider text-overlay-0 uppercase">
              Needs Attention
            </h2>
            <span class="text-[0.6875rem] text-overlay-0">Longest in stage</span>
          </div>

          {#if attentionItems.length === 0}
            <div class="rounded-lg border border-surface-0 bg-mantle p-4 text-xs text-subtext-0">
              No active candidates in open job pipelines yet.
            </div>
          {:else}
            <div class="flex flex-col divide-y divide-surface-0 rounded-lg border border-surface-0 bg-mantle">
              {#each attentionItems as item (item.card.application_id)}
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

        <!-- Recent Talent Pool -->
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

          {#if recentTalent.length === 0}
            <div class="rounded-lg border border-surface-0 bg-mantle p-4 text-xs text-subtext-0">
              Your Talent Pool is empty. Drop resumes anywhere or click Ingest CVs.
            </div>
          {:else}
            <div class="flex flex-col divide-y divide-surface-0 rounded-lg border border-surface-0 bg-mantle">
              {#each recentTalent as candidate (candidate.id)}
                <button
                  type="button"
                  onclick={() =>
                    void ats.selectCandidate(candidate.id, { expand: true })}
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
      </div>
    </div>
  </div>
</main>
