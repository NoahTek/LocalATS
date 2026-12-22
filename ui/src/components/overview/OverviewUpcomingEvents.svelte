<script lang="ts">
  import { ArrowRight, Calendar } from "@lucide/svelte";
  import { api, type CalendarEventItem, type CalendarEventType } from "../../lib/api";
  import { ats } from "../../lib/state.svelte";

  let upcomingEvents = $state<CalendarEventItem[]>([]);

  const eventDotClass: Record<CalendarEventType, string> = {
    interview: "bg-yellow",
    follow_up: "bg-sky",
    deadline: "bg-peach",
    other: "bg-mauve",
  };

  function formatEventWhen(ev: CalendarEventItem): string {
    if (!ev.starts_at) return "Time TBD";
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
</script>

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
