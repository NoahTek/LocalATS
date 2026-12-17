<script lang="ts">
  import { ChevronLeft, ChevronRight, Download, Plus } from "@lucide/svelte";
  import {
    api,
    type CalendarEventItem,
    type CalendarEventType,
    type Job,
  } from "../lib/api";
  import {
    addDays,
    dateKey,
    startOfDay,
    startOfWeekMonday,
  } from "../lib/calendar-utils";
  import {
    buildGoogleCalendarUrl,
    downloadCalendarEventIcs,
    downloadCalendarEventsIcs,
    openExternalUrl,
  } from "../lib/ics";
  import { ats } from "../lib/state.svelte";
  import CalendarAgendaView from "./CalendarAgendaView.svelte";
  import CalendarMonthView from "./CalendarMonthView.svelte";
  import CalendarWeekView from "./CalendarWeekView.svelte";
  import ContextMenu, { type ContextMenuItem } from "./ContextMenu.svelte";
  import Select from "./Select.svelte";

  type ViewMode = "week" | "month" | "agenda";

  let viewMode = $state<ViewMode>("week");
  let showAgendaNotes = $state(false);
  let anchorDate = $state(new Date());
  let typeFilter = $state<CalendarEventType | "all">("all");
  let clientFilter = $state<string>("all");
  let jobFilter = $state<string>("all");
  let hideCompleted = $state(false);

  let events = $state<CalendarEventItem[]>([]);
  let allJobs = $state<Job[]>([]);
  let loading = $state(false);
  let loadError = $state<string | null>(null);
  let draggedEventId = $state<number | null>(null);
  let dropTargetKey = $state<string | null>(null);
  let contextMenu = $state<{ x: number; y: number; event: CalendarEventItem } | null>(null);

  function openEventContextMenu(e: MouseEvent, ev: CalendarEventItem) {
    e.preventDefault();
    e.stopPropagation();
    contextMenu = { x: e.clientX, y: e.clientY, event: ev };
  }

  async function toggleEventStatus(ev: CalendarEventItem) {
    const nextStatus = ev.status === "completed" ? "scheduled" : "completed";
    try {
      const updated = await api.updateCalendarEvent(ev.id, { status: nextStatus });
      ats.eventCache = { ...ats.eventCache, [updated.id]: updated };
      ats.bumpCalendarRefresh();
    } catch (err) {
      ats.showNotice("error", `Failed to update event: ${String(err)}`);
    }
  }

  async function deleteEventFromMenu(ev: CalendarEventItem) {
    try {
      await api.deleteCalendarEvent(ev.id);
      if (ats.inspectedEventId === ev.id) ats.closeEventTab(ev.id);
      ats.showNotice("success", "Event deleted.");
      ats.bumpCalendarRefresh();
    } catch (err) {
      ats.showNotice("error", `Failed to delete event: ${String(err)}`);
    }
  }

  const contextMenuItems = $derived.by((): ContextMenuItem[] => {
    const ev = contextMenu?.event;
    if (!ev) return [];
    return [
      {
        label: "Add Note",
        icon: "note",
        onClick: () => {
          ats.pendingFocusNote = true;
          ats.openEventTab(ev, { focus: true });
        },
      },
      {
        label: ev.status === "completed" ? "Reopen" : "Mark Done",
        icon: ev.status === "completed" ? "reopen" : "done",
        onClick: () => void toggleEventStatus(ev),
      },
      {
        label: "Edit",
        icon: "edit",
        onClick: () => ats.openCalendarEventModal({ event: ev }),
      },
      {
        label: "Export .ics",
        icon: "download",
        onClick: () => downloadCalendarEventIcs(ev),
      },
      {
        label: "Add to Google Calendar",
        icon: "external",
        onClick: () => void openExternalUrl(buildGoogleCalendarUrl(ev)),
      },
      {
        label: "Delete",
        icon: "delete",
        danger: true,
        onClick: () => void deleteEventFromMenu(ev),
      },
    ];
  });

  const filteredFilterJobs = $derived.by(() => {
    if (clientFilter === "all") return allJobs;
    const cid = Number(clientFilter);
    return allJobs.filter((j) => j.client_id === cid);
  });

  const rangeBounds = $derived.by(() => {
    if (viewMode === "week") {
      const start = startOfWeekMonday(anchorDate);
      return { start, end: addDays(start, 7) };
    }
    if (viewMode === "month") {
      const firstOfMonth = new Date(anchorDate.getFullYear(), anchorDate.getMonth(), 1);
      const gridStart = startOfWeekMonday(firstOfMonth);
      return { start: gridStart, end: addDays(gridStart, 42) };
    }
    const start = startOfDay(anchorDate);
    return { start, end: addDays(start, 30) };
  });

  const periodTitle = $derived.by(() => {
    if (viewMode === "week") {
      const start = rangeBounds.start;
      const end = addDays(start, 6);
      const fmtShort = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });
      const fmtFull = new Intl.DateTimeFormat(undefined, {
        month: "short",
        day: "numeric",
        year: "numeric",
      });
      return `${fmtShort.format(start)} – ${fmtFull.format(end)}`;
    }
    if (viewMode === "month") {
      return new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric" }).format(
        anchorDate
      );
    }
    return `Next 30 Days from ${new Intl.DateTimeFormat(undefined, {
      month: "short",
      day: "numeric",
    }).format(rangeBounds.start)}`;
  });

  const weekDays = $derived.by(() => {
    const start = startOfWeekMonday(anchorDate);
    return Array.from({ length: 7 }, (_, i) => addDays(start, i));
  });

  const monthDays = $derived.by(() => {
    const firstOfMonth = new Date(anchorDate.getFullYear(), anchorDate.getMonth(), 1);
    const gridStart = startOfWeekMonday(firstOfMonth);
    return Array.from({ length: 42 }, (_, i) => addDays(gridStart, i));
  });

  async function loadEvents() {
    loading = true;
    loadError = null;
    try {
      events = await api.listCalendarEvents({
        start: rangeBounds.start.toISOString(),
        end: rangeBounds.end.toISOString(),
        event_type: typeFilter === "all" ? undefined : typeFilter,
        client_id: clientFilter === "all" ? undefined : Number(clientFilter),
        job_id: jobFilter === "all" ? undefined : Number(jobFilter),
      });
    } catch (err) {
      loadError = String(err);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void api.listJobs(null).then((jobs) => {
      allJobs = jobs;
    }).catch(() => {
      allJobs = ats.jobs;
    });
  });

  $effect(() => {
    void ats.calendarRefreshTick;
    void rangeBounds.start;
    void rangeBounds.end;
    void typeFilter;
    void clientFilter;
    void jobFilter;
    void loadEvents();
  });

  const visibleEvents = $derived.by(() =>
    hideCompleted ? events.filter((e) => e.status !== "completed" && e.status !== "cancelled") : events
  );

  const eventsByDay = $derived.by(() => {
    const map = new Map<string, CalendarEventItem[]>();
    for (const ev of visibleEvents) {
      const key = dateKey(new Date(ev.starts_at));
      const list = map.get(key) ?? [];
      list.push(ev);
      map.set(key, list);
    }
    return map;
  });

  const agendaGroups = $derived.by(() => {
    const groups: { key: string; date: Date; items: CalendarEventItem[] }[] = [];
    const seen = new Map<string, number>();
    for (const ev of visibleEvents) {
      const d = new Date(ev.starts_at);
      const key = dateKey(d);
      const idx = seen.get(key);
      if (idx === undefined) {
        seen.set(key, groups.length);
        groups.push({ key, date: startOfDay(d), items: [ev] });
      } else {
        groups[idx].items.push(ev);
      }
    }
    return groups;
  });

  function shiftPeriod(delta: number) {
    if (viewMode === "week") {
      anchorDate = addDays(anchorDate, delta * 7);
    } else if (viewMode === "month") {
      anchorDate = new Date(anchorDate.getFullYear(), anchorDate.getMonth() + delta, 1);
    } else {
      anchorDate = addDays(anchorDate, delta * 14);
    }
  }

  function openNewAt(day: Date, hour = 10) {
    const d = new Date(day.getFullYear(), day.getMonth(), day.getDate(), hour, 0, 0, 0);
    ats.openCalendarEventModal({ defaultStartsAt: d.toISOString() });
  }

  async function rescheduleEventTo(targetDay: Date, targetHour?: number) {
    const id = draggedEventId;
    draggedEventId = null;
    dropTargetKey = null;
    if (id === null) return;
    const ev = events.find((e) => e.id === id);
    if (!ev) return;

    const oldStart = new Date(ev.starts_at);
    const newStart = new Date(
      targetDay.getFullYear(),
      targetDay.getMonth(),
      targetDay.getDate(),
      targetHour !== undefined ? targetHour : oldStart.getHours(),
      targetHour !== undefined ? (ev.all_day ? 0 : oldStart.getMinutes()) : oldStart.getMinutes(),
      0,
      0
    );

    if (newStart.getTime() === oldStart.getTime() && !(targetHour !== undefined && ev.all_day)) {
      return;
    }

    const durationMs = ev.ends_at
      ? Math.max(0, new Date(ev.ends_at).getTime() - oldStart.getTime())
      : 45 * 60 * 1000;
    const nextAllDay = targetHour !== undefined ? false : ev.all_day;
    const newEnd = ev.ends_at || nextAllDay !== ev.all_day
      ? new Date(newStart.getTime() + durationMs).toISOString()
      : null;

    try {
      await api.updateCalendarEvent(ev.id, {
        starts_at: newStart.toISOString(),
        ends_at: nextAllDay ? ev.ends_at : newEnd,
        all_day: nextAllDay,
      });
      ats.showNotice("success", "Event rescheduled.");
      ats.bumpCalendarRefresh();
    } catch (err) {
      ats.showNotice("error", `Failed to reschedule event: ${String(err)}`);
    }
  }

  const today = new Date();
</script>

<main class="flex min-w-0 flex-1 flex-col overflow-hidden bg-base">
  <!-- Header Bar -->
  <div class="flex flex-wrap items-center justify-between gap-3 border-b border-surface-0 bg-mantle px-5 py-3">
    <div class="flex items-center gap-2">
      <div class="flex items-center rounded-md border border-surface-1 bg-base p-0.5">
        <button
          type="button"
          onclick={() => shiftPeriod(-1)}
          class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
          aria-label="Previous period"
        >
          <ChevronLeft class="size-4" />
        </button>
        <button
          type="button"
          onclick={() => (anchorDate = new Date())}
          class="cursor-pointer rounded px-2.5 py-1 text-xs font-medium text-text transition hover:bg-surface-0"
        >
          Today
        </button>
        <button
          type="button"
          onclick={() => shiftPeriod(1)}
          class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
          aria-label="Next period"
        >
          <ChevronRight class="size-4" />
        </button>
      </div>
      <h1 class="ml-1 text-sm font-semibold text-text">{periodTitle}</h1>
    </div>

    <div class="flex items-center gap-2.5">
      {#if viewMode === "agenda"}
        <label class="flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-0 bg-base px-2.5 py-1 text-xs text-subtext-1 hover:border-surface-1">
          <input type="checkbox" bind:checked={showAgendaNotes} class="size-3 accent-blue" />
          <span>Notes</span>
        </label>
      {/if}

      <div class="flex items-center rounded-md border border-surface-1 bg-base p-0.5 text-xs">
        {#each ["week", "month", "agenda"] as mode (mode)}
          <button
            type="button"
            onclick={() => (viewMode = mode as ViewMode)}
            class={`cursor-pointer rounded px-2.5 py-1 capitalize transition ${
              viewMode === mode
                ? "bg-surface-1 font-semibold text-rosewater"
                : "text-subtext-0 hover:text-text"
            }`}
          >
            {mode}
          </button>
        {/each}
      </div>

      <button
        type="button"
        onclick={() => downloadCalendarEventsIcs(visibleEvents)}
        disabled={visibleEvents.length === 0}
        title={visibleEvents.length === 0
          ? "No visible events to export"
          : `Export ${visibleEvents.length} visible event${visibleEvents.length === 1 ? "" : "s"} as .ics`}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-subtext-1 transition hover:border-surface-2 hover:text-text disabled:cursor-not-allowed disabled:opacity-50"
      >
        <Download class="size-3.5" />
        <span>Export .ics</span>
      </button>

      <button
        type="button"
        onclick={() => ats.openCalendarEventModal()}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110"
      >
        <Plus class="size-3.5" />
        <span>New Event</span>
      </button>
    </div>
  </div>

  <!-- Filter Bar -->
  <div class="flex flex-wrap items-center gap-2.5 border-b border-surface-0 bg-mantle/60 px-5 py-2 text-xs">
    <Select
      bind:value={typeFilter}
      ariaLabel="Filter by event type"
      class="w-36"
      options={[
        { value: "all", label: "All Types" },
        { value: "interview", label: "Interviews" },
        { value: "follow_up", label: "Follow-ups" },
        { value: "deadline", label: "Deadlines" },
        { value: "other", label: "Other" },
      ]}
    />

    <Select
      bind:value={clientFilter}
      ariaLabel="Filter by client"
      class="w-44"
      searchable={ats.clients.length > 6}
      onchange={(nextClient) => {
        if (nextClient !== "all" && jobFilter !== "all") {
          const j = allJobs.find((item) => item.id === Number(jobFilter));
          if (j && j.client_id !== Number(nextClient)) {
            jobFilter = "all";
          }
        }
      }}
      options={[
        { value: "all", label: "All Clients" },
        ...ats.clients.map((cl) => ({ value: String(cl.id), label: cl.name })),
      ]}
    />

    <Select
      bind:value={jobFilter}
      ariaLabel="Filter by job"
      class="w-56"
      searchable={filteredFilterJobs.length > 6}
      options={[
        { value: "all", label: "All Jobs" },
        ...filteredFilterJobs.map((j) => {
          const cl =
            clientFilter === "all" ? ats.clients.find((c) => c.id === j.client_id) : null;
          return {
            value: String(j.id),
            label: cl ? `${cl.name} — ${j.title}` : j.title,
          };
        }),
      ]}
    />

    <label class="ml-auto inline-flex cursor-pointer items-center gap-1.5 text-subtext-0">
      <input type="checkbox" bind:checked={hideCompleted} class="size-3.5 accent-blue" />
      <span>Hide completed</span>
    </label>
  </div>

  {#if loadError}
    <div class="m-4 rounded-md border border-red/40 bg-red/10 px-3 py-2 text-xs text-red">
      Failed to load calendar events: {loadError}
    </div>
  {/if}

  <!-- Body: Calendar Grid -->
  <div class="flex min-h-0 flex-1 overflow-hidden">
    <div class="min-w-0 flex-1 overflow-auto p-4">
      {#if loading && events.length === 0}
        <div class="flex h-full items-center justify-center text-xs text-subtext-0">
          Loading calendar...
        </div>
      {:else if viewMode === "week"}
        <CalendarWeekView
          {weekDays}
          {today}
          {eventsByDay}
          {draggedEventId}
          {dropTargetKey}
          onOpenNewAt={openNewAt}
          onContextMenu={openEventContextMenu}
          onDragStart={(id) => (draggedEventId = id)}
          onDragEnd={() => {
            draggedEventId = null;
            dropTargetKey = null;
          }}
          onSetDropTarget={(key) => (dropTargetKey = key)}
          onReschedule={(day, hour) => void rescheduleEventTo(day, hour)}
        />
      {:else if viewMode === "month"}
        <CalendarMonthView
          {monthDays}
          {anchorDate}
          {today}
          {eventsByDay}
          {draggedEventId}
          {dropTargetKey}
          onOpenNewAt={openNewAt}
          onContextMenu={openEventContextMenu}
          onDragStart={(id) => (draggedEventId = id)}
          onDragEnd={() => {
            draggedEventId = null;
            dropTargetKey = null;
          }}
          onSetDropTarget={(key) => (dropTargetKey = key)}
          onReschedule={(day) => void rescheduleEventTo(day)}
        />
      {:else}
        <CalendarAgendaView
          {agendaGroups}
          showNotes={showAgendaNotes}
          onContextMenu={openEventContextMenu}
        />
      {/if}
    </div>
  </div>

  {#if contextMenu}
    <ContextMenu
      x={contextMenu.x}
      y={contextMenu.y}
      items={contextMenuItems}
      onClose={() => (contextMenu = null)}
    />
  {/if}
</main>
