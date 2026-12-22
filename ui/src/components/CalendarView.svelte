<script lang="ts">
  import { Clock, UserRound } from "@lucide/svelte";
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
    typeBadgeClass,
  } from "../lib/calendar-utils";
  import {
    buildGoogleCalendarUrl,
    downloadCalendarEventIcs,
    downloadCalendarEventsIcs,
    openExternalUrl,
  } from "../lib/ics";
  import { ats } from "../lib/state.svelte";
  import CalendarFilterBar from "./calendar/CalendarFilterBar.svelte";
  import CalendarToolbar, { type CalendarViewMode } from "./calendar/CalendarToolbar.svelte";
  import CalendarAgendaView from "./CalendarAgendaView.svelte";
  import CalendarMonthView from "./CalendarMonthView.svelte";
  import CalendarWeekView from "./CalendarWeekView.svelte";
  import ContextMenu, { type ContextMenuItem } from "./ContextMenu.svelte";

  let viewMode = $state<CalendarViewMode>("week");
  let showAgendaNotes = $state(false);
  let anchorDate = $state(new Date());
  let typeFilter = $state<CalendarEventType | "all">("all");
  let clientFilter = $state<string>("all");
  let jobFilter = $state<string>("all");
  let hideCompleted = $state(false);

  let events = $state<CalendarEventItem[]>([]);
  let unscheduledEvents = $state<CalendarEventItem[]>([]);
  let allJobs = $state<Job[]>([]);
  let loading = $state(false);
  let loadError = $state<string | null>(null);
  let eventsReqId = 0;
  let jobsReqId = 0;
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
    const items: ContextMenuItem[] = [
      {
        label: "Add Note",
        icon: "note",
        onClick: () => {
          ats.pendingFocusNote = true;
          ats.openEventTab(ev, { focus: true });
        },
      },
    ];
    if (ev.status !== "unscheduled") {
      items.push({
        label: ev.status === "completed" ? "Reopen" : "Mark Done",
        icon: ev.status === "completed" ? "reopen" : "done",
        onClick: () => void toggleEventStatus(ev),
      });
    }
    items.push({
      label: ev.status === "unscheduled" ? "Schedule" : "Edit",
      icon: "edit",
      onClick: () => ats.openCalendarEventModal({ event: ev }),
    });
    if (ev.starts_at) {
      items.push(
        {
          label: "Export .ics",
          icon: "download",
          onClick: () => downloadCalendarEventIcs(ev),
        },
        {
          label: "Add to Google Calendar",
          icon: "external",
          onClick: () => {
            void openExternalUrl(buildGoogleCalendarUrl(ev)).catch((err) => {
              ats.showNotice("error", `Failed to open external URL: ${String(err)}`);
            });
          },
        }
      );
    }
    items.push({
      label: "Delete",
      icon: "delete",
      danger: true,
      onClick: () => void deleteEventFromMenu(ev),
    });
    return items;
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
    const reqId = ++eventsReqId;
    loading = true;
    loadError = null;
    try {
      const commonFilters = {
        event_type: typeFilter === "all" ? undefined : typeFilter,
        client_id: clientFilter === "all" ? undefined : Number(clientFilter),
        job_id: jobFilter === "all" ? undefined : Number(jobFilter),
      };
      const [nextEvents, nextUnscheduled] = await Promise.all([
        api.listCalendarEvents({
          start: rangeBounds.start.toISOString(),
          end: rangeBounds.end.toISOString(),
          ...commonFilters,
        }),
        api.listCalendarEvents({
          status: "unscheduled",
          ...commonFilters,
        }),
      ]);
      if (reqId !== eventsReqId) return;
      events = nextEvents;
      unscheduledEvents = nextUnscheduled;
    } catch (err) {
      if (reqId !== eventsReqId) return;
      loadError = String(err);
    } finally {
      if (reqId === eventsReqId) {
        loading = false;
      }
    }
  }

  $effect(() => {
    void ats.jobs;
    void ats.allJobsCache;
    void ats.calendarRefreshTick;
    const reqId = ++jobsReqId;
    void api
      .listJobs(null)
      .then((jobs) => {
        if (reqId === jobsReqId) allJobs = jobs;
      })
      .catch(() => {
        if (reqId === jobsReqId) allJobs = ats.jobs;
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
      if (!ev.starts_at) continue;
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
      if (!ev.starts_at) continue;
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
    const ev =
      events.find((e) => e.id === id) ?? unscheduledEvents.find((e) => e.id === id);
    if (!ev) return;

    if (!ev.starts_at) {
      const newStart = new Date(
        targetDay.getFullYear(),
        targetDay.getMonth(),
        targetDay.getDate(),
        targetHour !== undefined ? targetHour : 10,
        0,
        0,
        0
      );
      const newEnd = new Date(newStart.getTime() + 45 * 60 * 1000);
      try {
        await api.updateCalendarEvent(ev.id, {
          status: "scheduled",
          starts_at: newStart.toISOString(),
          ends_at: newEnd.toISOString(),
          all_day: false,
        });
        ats.showNotice("success", "Event scheduled.");
        ats.bumpCalendarRefresh();
      } catch (err) {
        ats.showNotice("error", `Failed to schedule event: ${String(err)}`);
      }
      return;
    }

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
    let newEnd: string | null = null;
    if (ev.ends_at) {
      if (nextAllDay) {
        const oldEnd = new Date(ev.ends_at);
        const dayDelta = Math.round(
          (startOfDay(targetDay).getTime() - startOfDay(oldStart).getTime()) /
            (24 * 60 * 60 * 1000)
        );
        newEnd = addDays(oldEnd, dayDelta).toISOString();
      } else {
        newEnd = new Date(newStart.getTime() + durationMs).toISOString();
      }
    } else if (nextAllDay !== ev.all_day) {
      newEnd = new Date(newStart.getTime() + durationMs).toISOString();
    }

    try {
      await api.updateCalendarEvent(ev.id, {
        starts_at: newStart.toISOString(),
        ends_at: newEnd,
        all_day: nextAllDay,
      });
      ats.showNotice("success", "Event rescheduled.");
      ats.bumpCalendarRefresh();
    } catch (err) {
      ats.showNotice("error", `Failed to reschedule event: ${String(err)}`);
    }
  }

  function handleClientFilterChange(nextClient: string) {
    clientFilter = nextClient;
    if (nextClient !== "all" && jobFilter !== "all") {
      const j = allJobs.find((item) => item.id === Number(jobFilter));
      if (j && j.client_id !== Number(nextClient)) {
        jobFilter = "all";
      }
    }
  }

  const today = new Date();
</script>

<main class="flex min-w-0 flex-1 flex-col overflow-hidden bg-base">
  <CalendarToolbar
    {periodTitle}
    {viewMode}
    {showAgendaNotes}
    visibleEventCount={visibleEvents.length}
    onShiftPeriod={shiftPeriod}
    onToday={() => (anchorDate = new Date())}
    onViewModeChange={(mode) => (viewMode = mode)}
    onToggleAgendaNotes={(checked) => (showAgendaNotes = checked)}
    onExportIcs={() => downloadCalendarEventsIcs(visibleEvents)}
    onNewEvent={() => ats.openCalendarEventModal()}
  />

  <CalendarFilterBar
    {typeFilter}
    {clientFilter}
    {jobFilter}
    {hideCompleted}
    filteredJobs={filteredFilterJobs}
    onTypeFilterChange={(value) => (typeFilter = value)}
    onClientFilterChange={handleClientFilterChange}
    onJobFilterChange={(value) => (jobFilter = value)}
    onToggleHideCompleted={(checked) => (hideCompleted = checked)}
  />

  {#if loadError}
    <div class="m-4 rounded-md border border-red/40 bg-red/10 px-3 py-2 text-xs text-red">
      Failed to load calendar events: {loadError}
    </div>
  {/if}

  {#if unscheduledEvents.length > 0}
    <div class="border-b border-surface-0 bg-mantle/50 px-4 py-2.5">
      <div class="mb-2 flex items-center justify-between">
        <div class="flex items-center gap-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
          <Clock class="size-3.5 text-yellow" />
          <span>To be scheduled ({unscheduledEvents.length})</span>
        </div>
        <span class="text-[0.6875rem] text-subtext-0">
          Drag onto the calendar or double-click to set a time
        </span>
      </div>
      <div class="flex flex-wrap gap-2">
        {#each unscheduledEvents as ev (ev.id)}
          <button
            type="button"
            draggable="true"
            ondragstart={(e) => {
              e.stopPropagation();
              draggedEventId = ev.id;
              e.dataTransfer?.setData("text/plain", String(ev.id));
            }}
            ondragend={() => {
              draggedEventId = null;
              dropTargetKey = null;
            }}
            ondblclick={() => ats.openEventTab(ev, { focus: true })}
            oncontextmenu={(e) => openEventContextMenu(e, ev)}
            class={`inline-flex max-w-xs cursor-grab items-center gap-2 rounded-md border border-dashed px-2.5 py-1.5 text-left text-[0.6875rem] transition active:cursor-grabbing ${
              typeBadgeClass[ev.event_type]
            } ${ats.inspectedEventId === ev.id ? "ring-1 ring-blue" : ""} ${
              draggedEventId === ev.id ? "opacity-40" : ""
            }`}
          >
            <span class="truncate font-semibold">{ev.title}</span>
            {#if ev.candidate_name}
              <span class="inline-flex shrink-0 items-center gap-1 opacity-80">
                <UserRound class="size-2.5 shrink-0" />
                <span class="max-w-[120px] truncate">{ev.candidate_name}</span>
              </span>
            {/if}
          </button>
        {/each}
      </div>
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
