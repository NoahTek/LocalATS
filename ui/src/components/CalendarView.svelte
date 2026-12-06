<script lang="ts">
  import {
    BriefcaseBusiness,
    Building2,
    Calendar as CalendarIcon,
    CheckCircle2,
    ChevronLeft,
    ChevronRight,
    Clock,
    Download,
    MapPin,
    Pencil,
    Plus,
    RotateCcw,
    Trash2,
    UserRound,
  } from "@lucide/svelte";
  import {
    api,
    type CalendarEventItem,
    type CalendarEventType,
    type Job,
  } from "../lib/api";
  import { downloadCalendarEventIcs } from "../lib/ics";
  import { ats } from "../lib/state.svelte";
  import ContextMenu, { type ContextMenuItem } from "./ContextMenu.svelte";
  import Select from "./Select.svelte";

  type ViewMode = "week" | "month" | "agenda";

  const HOURS = Array.from({ length: 12 }, (_, i) => i + 8); // 08:00 - 19:00

  const typeLabel: Record<CalendarEventType, string> = {
    interview: "Interview",
    follow_up: "Follow-up",
    deadline: "Deadline",
    other: "Other",
  };

  const typeBadgeClass: Record<CalendarEventType, string> = {
    interview: "border-yellow/40 bg-yellow/15 text-yellow",
    follow_up: "border-sky/40 bg-sky/15 text-sky",
    deadline: "border-peach/40 bg-peach/15 text-peach",
    other: "border-mauve/40 bg-mauve/15 text-mauve",
  };

  const typeDotClass: Record<CalendarEventType, string> = {
    interview: "bg-yellow",
    follow_up: "bg-sky",
    deadline: "bg-peach",
    other: "bg-mauve",
  };

  let viewMode = $state<ViewMode>("week");
  let anchorDate = $state(new Date());
  let typeFilter = $state<CalendarEventType | "all">("all");
  let clientFilter = $state<string>("all");
  let jobFilter = $state<string>("all");
  let hideCompleted = $state(false);

  let events = $state<CalendarEventItem[]>([]);
  let allJobs = $state<Job[]>([]);
  let loading = $state(false);
  let loadError = $state<string | null>(null);
  let selectedEventId = $state<number | null>(null);
  let draggedEventId = $state<number | null>(null);
  let dropTargetKey = $state<string | null>(null);
  let contextMenu = $state<{ x: number; y: number; event: CalendarEventItem } | null>(null);

  function linkedSummary(ev: CalendarEventItem): string {
    return [ev.candidate_name, ev.job_title, ev.client_name].filter(Boolean).join(" · ");
  }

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
        label: "Inspect",
        icon: "note",
        onClick: () => ats.openEventTab(ev, { focus: true }),
      },
      {
        label: ev.status === "completed" ? "Reopen" : "Mark Done",
        icon: "pipeline",
        onClick: () => void toggleEventStatus(ev),
      },
      {
        label: "Edit",
        icon: "edit",
        onClick: () => ats.openCalendarEventModal({ event: ev }),
      },
      {
        label: "Export .ics",
        icon: "submit",
        onClick: () => downloadCalendarEventIcs(ev),
      },
      {
        label: "Delete",
        icon: "delete",
        danger: true,
        onClick: () => void deleteEventFromMenu(ev),
      },
    ];
    return items;
  });

  const filteredFilterJobs = $derived.by(() => {
    if (clientFilter === "all") return allJobs;
    const cid = Number(clientFilter);
    return allJobs.filter((j) => j.client_id === cid);
  });

  function startOfDay(d: Date): Date {
    return new Date(d.getFullYear(), d.getMonth(), d.getDate(), 0, 0, 0, 0);
  }

  function addDays(d: Date, days: number): Date {
    const copy = new Date(d);
    copy.setDate(copy.getDate() + days);
    return copy;
  }

  function startOfWeekMonday(d: Date): Date {
    const day = d.getDay();
    const diff = day === 0 ? -6 : 1 - day;
    return startOfDay(addDays(d, diff));
  }

  function dateKey(d: Date): string {
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  }

  function isSameDay(a: Date, b: Date): boolean {
    return (
      a.getFullYear() === b.getFullYear() &&
      a.getMonth() === b.getMonth() &&
      a.getDate() === b.getDate()
    );
  }

  const rangeBounds = $derived.by(() => {
    if (viewMode === "week") {
      const start = startOfWeekMonday(anchorDate);
      const end = addDays(start, 7);
      return { start, end };
    }
    if (viewMode === "month") {
      const firstOfMonth = new Date(anchorDate.getFullYear(), anchorDate.getMonth(), 1);
      const gridStart = startOfWeekMonday(firstOfMonth);
      const gridEnd = addDays(gridStart, 42);
      return { start: gridStart, end: gridEnd };
    }
    // agenda: 30 days from start of anchor day
    const start = startOfDay(anchorDate);
    const end = addDays(start, 30);
    return { start, end };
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
      const res = await api.listCalendarEvents({
        start: rangeBounds.start.toISOString(),
        end: rangeBounds.end.toISOString(),
        event_type: typeFilter === "all" ? undefined : typeFilter,
        client_id: clientFilter === "all" ? undefined : Number(clientFilter),
        job_id: jobFilter === "all" ? undefined : Number(jobFilter),
      });
      events = res;
      if (selectedEventId !== null && !res.some((e) => e.id === selectedEventId)) {
        selectedEventId = res[0]?.id ?? null;
      }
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
    // Track reactive dependencies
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

  const selectedEvent = $derived(
    visibleEvents.find((e) => e.id === selectedEventId) ??
      events.find((e) => e.id === selectedEventId) ??
      null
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

  function formatTime(iso: string): string {
    return new Intl.DateTimeFormat(undefined, {
      hour: "numeric",
      minute: "2-digit",
    }).format(new Date(iso));
  }

  function formatFullDateTime(ev: CalendarEventItem): string {
    const start = new Date(ev.starts_at);
    const dateStr = new Intl.DateTimeFormat(undefined, {
      weekday: "short",
      month: "short",
      day: "numeric",
      year: "numeric",
    }).format(start);
    if (ev.all_day) return `${dateStr} • All day`;
    const startTime = formatTime(ev.starts_at);
    const endTime = ev.ends_at ? ` – ${formatTime(ev.ends_at)}` : "";
    return `${dateStr} • ${startTime}${endTime}`;
  }

  function openNewAt(day: Date, hour = 10) {
    const d = new Date(day.getFullYear(), day.getMonth(), day.getDate(), hour, 0, 0, 0);
    ats.openCalendarEventModal({ defaultStartsAt: d.toISOString() });
  }

  async function toggleStatus(ev: CalendarEventItem) {
    const nextStatus = ev.status === "completed" ? "scheduled" : "completed";
    try {
      await api.updateCalendarEvent(ev.id, { status: nextStatus });
      ats.bumpCalendarRefresh();
    } catch (err) {
      ats.showNotice("error", `Failed to update event: ${String(err)}`);
    }
  }

  async function removeEvent(ev: CalendarEventItem) {
    try {
      await api.deleteCalendarEvent(ev.id);
      if (selectedEventId === ev.id) selectedEventId = null;
      ats.showNotice("success", "Event deleted.");
      ats.bumpCalendarRefresh();
    } catch (err) {
      ats.showNotice("error", `Failed to delete event: ${String(err)}`);
    }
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

  <!-- Body: Calendar Grid + Selected Event Detail Pane -->
  <div class="flex min-h-0 flex-1 overflow-hidden">
    <div class="min-w-0 flex-1 overflow-auto p-4">
      {#if loading && events.length === 0}
        <div class="flex h-full items-center justify-center text-xs text-subtext-0">
          Loading calendar...
        </div>
      {:else if viewMode === "week"}
        <!-- Week View -->
        <div class="min-w-[700px] overflow-hidden rounded-lg border border-surface-0 bg-mantle">
          <!-- Day Headers -->
          <div class="grid grid-cols-[60px_repeat(7,minmax(0,1fr))] border-b border-surface-0 bg-crust/50">
            <div class="border-r border-surface-0 p-2 text-[0.625rem] font-semibold text-overlay-0">
              TIME
            </div>
            {#each weekDays as day (day.toISOString())}
              {@const isToday = isSameDay(day, today)}
              <button
                type="button"
                onclick={() => openNewAt(day, 10)}
                class="flex cursor-pointer flex-col items-center border-r border-surface-0 px-2 py-2 text-center transition last:border-r-0 hover:bg-surface-0/50"
                title="Click to schedule event on this day"
              >
                <span class="text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
                  {new Intl.DateTimeFormat(undefined, { weekday: "short" }).format(day)}
                </span>
                <span
                  class={`mt-0.5 flex size-6 items-center justify-center rounded-full text-xs font-semibold ${
                    isToday ? "bg-blue text-on-accent" : "text-text"
                  }`}
                >
                  {day.getDate()}
                </span>
              </button>
            {/each}
          </div>

          <!-- All-day / Deadline Strip -->
          <div class="grid grid-cols-[60px_repeat(7,minmax(0,1fr))] border-b border-surface-0 bg-base/40">
            <div class="border-r border-surface-0 px-1.5 py-2 text-[0.625rem] text-overlay-0">
              All day
            </div>
            {#each weekDays as day (day.toISOString())}
              {@const dayEvents = (eventsByDay.get(dateKey(day)) ?? []).filter(
                (e) => e.all_day || new Date(e.starts_at).getHours() < 8 || new Date(e.starts_at).getHours() > 19
              )}
              <div class="flex min-h-[32px] flex-col gap-1 border-r border-surface-0 p-1 last:border-r-0">
                {#each dayEvents as ev (ev.id)}
                  <button
                    type="button"
                    onclick={(e) => e.stopPropagation()}
                    ondblclick={() => ats.openEventTab(ev, { focus: true })}
                    oncontextmenu={(e) => openEventContextMenu(e, ev)}
                    class={`w-full cursor-pointer rounded border px-1.5 py-0.5 text-left text-[0.6875rem] font-medium transition ${
                      typeBadgeClass[ev.event_type]
                    } ${ev.status === "completed" ? "line-through opacity-60" : ""} ${
                      ats.inspectedEventId === ev.id ? "ring-1 ring-blue" : ""
                    }`}
                  >
                    <div class="truncate">{ev.title}</div>
                    {#if ev.candidate_name}
                      <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                        <UserRound class="size-2.5 shrink-0" />
                        <span class="truncate">{ev.candidate_name}</span>
                      </div>
                    {/if}
                    {#if ev.job_title}
                      <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                        <BriefcaseBusiness class="size-2.5 shrink-0" />
                        <span class="truncate">{ev.job_title}</span>
                      </div>
                    {/if}
                    {#if ev.client_name}
                      <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                        <Building2 class="size-2.5 shrink-0" />
                        <span class="truncate">{ev.client_name}</span>
                      </div>
                    {/if}
                  </button>
                {/each}
              </div>
            {/each}
          </div>

          <!-- Hourly Rows (08:00 - 19:00) -->
          {#each HOURS as hour (hour)}
            <div class="grid grid-cols-[60px_repeat(7,minmax(0,1fr))] border-b border-surface-0/70 last:border-b-0">
              <div class="border-r border-surface-0 px-2 py-2 text-right text-[0.625rem] text-overlay-0">
                {String(hour).padStart(2, "0")}:00
              </div>
              {#each weekDays as day (day.toISOString())}
                {@const slotEvents = (eventsByDay.get(dateKey(day)) ?? []).filter(
                  (e) => !e.all_day && new Date(e.starts_at).getHours() === hour
                )}
                {@const slotKey = `${dateKey(day)}-${hour}`}
                <div
                  role="button"
                  tabindex="0"
                  onclick={() => openNewAt(day, hour)}
                  onkeydown={(e) => e.key === "Enter" && openNewAt(day, hour)}
                  ondragover={(e) => {
                    if (draggedEventId !== null) {
                      e.preventDefault();
                      dropTargetKey = slotKey;
                    }
                  }}
                  ondragleave={() => {
                    if (dropTargetKey === slotKey) dropTargetKey = null;
                  }}
                  ondrop={(e) => {
                    e.preventDefault();
                    void rescheduleEventTo(day, hour);
                  }}
                  class={`min-h-[44px] cursor-pointer border-r border-surface-0/70 p-1 transition last:border-r-0 hover:bg-surface-0/40 ${
                    dropTargetKey === slotKey ? "bg-blue/15 ring-1 ring-inset ring-blue" : ""
                  }`}
                >
                  <div class="flex flex-col gap-1">
                    {#each slotEvents as ev (ev.id)}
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
                        onclick={(e) => e.stopPropagation()}
                        ondblclick={(e) => {
                          e.stopPropagation();
                          ats.openEventTab(ev, { focus: true });
                        }}
                        oncontextmenu={(e) => openEventContextMenu(e, ev)}
                        class={`w-full cursor-grab rounded border px-1.5 py-0.5 text-left text-[0.6875rem] transition active:cursor-grabbing ${
                          typeBadgeClass[ev.event_type]
                        } ${ev.status === "completed" ? "line-through opacity-60" : ""} ${
                          ats.inspectedEventId === ev.id ? "ring-1 ring-blue" : ""
                        } ${draggedEventId === ev.id ? "opacity-40" : ""}`}
                      >
                        <div class="truncate">
                          <span class="font-semibold">{formatTime(ev.starts_at)}</span>
                          <span class="ml-1">{ev.title}</span>
                        </div>
                        {#if ev.candidate_name}
                          <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                            <UserRound class="size-2.5 shrink-0" />
                            <span class="truncate">{ev.candidate_name}</span>
                          </div>
                        {/if}
                        {#if ev.job_title}
                          <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                            <BriefcaseBusiness class="size-2.5 shrink-0" />
                            <span class="truncate">{ev.job_title}</span>
                          </div>
                        {/if}
                        {#if ev.client_name}
                          <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                            <Building2 class="size-2.5 shrink-0" />
                            <span class="truncate">{ev.client_name}</span>
                          </div>
                        {/if}
                      </button>
                    {/each}
                  </div>
                </div>
              {/each}
            </div>
          {/each}
        </div>
      {:else if viewMode === "month"}
        <!-- Month View -->
        <div class="overflow-hidden rounded-lg border border-surface-0 bg-mantle">
          <div class="grid grid-cols-7 border-b border-surface-0 bg-crust/50">
            {#each ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] as wd (wd)}
              <div class="border-r border-surface-0 px-2 py-2 text-center text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase last:border-r-0">
                {wd}
              </div>
            {/each}
          </div>

          <div class="grid grid-cols-7">
            {#each monthDays as day (day.toISOString())}
              {@const inMonth = day.getMonth() === anchorDate.getMonth()}
              {@const isToday = isSameDay(day, today)}
              {@const dayEvents = eventsByDay.get(dateKey(day)) ?? []}
              {@const cellKey = `month-${dateKey(day)}`}
              <div
                role="button"
                tabindex="0"
                onclick={() => openNewAt(day, 10)}
                onkeydown={(e) => e.key === "Enter" && openNewAt(day, 10)}
                ondragover={(e) => {
                  if (draggedEventId !== null) {
                    e.preventDefault();
                    dropTargetKey = cellKey;
                  }
                }}
                ondragleave={() => {
                  if (dropTargetKey === cellKey) dropTargetKey = null;
                }}
                ondrop={(e) => {
                  e.preventDefault();
                  void rescheduleEventTo(day);
                }}
                class={`min-h-[104px] cursor-pointer border-r border-b border-surface-0 p-1.5 transition hover:bg-surface-0/35 ${
                  inMonth ? "bg-mantle" : "bg-crust/40 opacity-60"
                } ${dropTargetKey === cellKey ? "bg-blue/15 ring-1 ring-inset ring-blue" : ""}`}
              >
                <div class="mb-1 flex items-center justify-between">
                  <span
                    class={`flex size-5 items-center justify-center rounded-full text-[0.6875rem] font-semibold ${
                      isToday ? "bg-blue text-on-accent" : "text-subtext-0"
                    }`}
                  >
                    {day.getDate()}
                  </span>
                </div>
                <div class="flex flex-col gap-1">
                  {#each dayEvents.slice(0, 3) as ev (ev.id)}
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
                      onclick={(e) => e.stopPropagation()}
                      ondblclick={(e) => {
                        e.stopPropagation();
                        ats.openEventTab(ev, { focus: true });
                      }}
                      oncontextmenu={(e) => openEventContextMenu(e, ev)}
                      class={`w-full cursor-grab rounded border px-1.5 py-0.5 text-left text-[0.6875rem] transition active:cursor-grabbing ${
                        typeBadgeClass[ev.event_type]
                      } ${ev.status === "completed" ? "line-through opacity-60" : ""} ${
                        ats.inspectedEventId === ev.id ? "ring-1 ring-blue" : ""
                      } ${draggedEventId === ev.id ? "opacity-40" : ""}`}
                    >
                      <div class="truncate">
                        {ev.all_day ? "" : `${formatTime(ev.starts_at)} `}
                        {ev.title}
                      </div>
                      {#if ev.candidate_name}
                        <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                          <UserRound class="size-2.5 shrink-0" />
                          <span class="truncate">{ev.candidate_name}</span>
                        </div>
                      {/if}
                      {#if ev.job_title}
                        <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                          <BriefcaseBusiness class="size-2.5 shrink-0" />
                          <span class="truncate">{ev.job_title}</span>
                        </div>
                      {/if}
                      {#if ev.client_name}
                        <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-80">
                          <Building2 class="size-2.5 shrink-0" />
                          <span class="truncate">{ev.client_name}</span>
                        </div>
                      {/if}
                    </button>
                  {/each}
                  {#if dayEvents.length > 3}
                    <div class="px-1 text-[0.625rem] text-overlay-0">
                      +{dayEvents.length - 3} more
                    </div>
                  {/if}
                </div>
              </div>
            {/each}
          </div>
        </div>
      {:else}
        <!-- Agenda View -->
        {#if agendaGroups.length === 0}
          <div class="flex h-64 flex-col items-center justify-center rounded-lg border border-dashed border-surface-1 bg-mantle/50 text-center">
            <CalendarIcon class="mb-2 size-7 text-overlay-0" />
            <div class="text-xs font-medium text-text">No upcoming events in this range</div>
            <div class="mt-1 text-[0.6875rem] text-subtext-0">
              Schedule an interview, follow-up reminder, or offer deadline.
            </div>
            <button
              type="button"
              onclick={() => ats.openCalendarEventModal()}
              class="mt-3 inline-flex cursor-pointer items-center gap-1 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent"
            >
              <Plus class="size-3.5" />
              <span>Schedule Event</span>
            </button>
          </div>
        {:else}
          <div class="space-y-4">
            {#each agendaGroups as group (group.key)}
              <div class="rounded-lg border border-surface-0 bg-mantle">
                <div class="border-b border-surface-0 bg-crust/40 px-4 py-2 text-xs font-semibold text-text">
                  {new Intl.DateTimeFormat(undefined, {
                    weekday: "long",
                    month: "short",
                    day: "numeric",
                  }).format(group.date)}
                </div>
                <div class="divide-y divide-surface-0">
                  {#each group.items as ev (ev.id)}
                    <button
                      type="button"
                      ondblclick={() => ats.openEventTab(ev, { focus: true })}
                      oncontextmenu={(e) => openEventContextMenu(e, ev)}
                      class={`flex w-full cursor-pointer items-center justify-between gap-3 px-4 py-2.5 text-left transition hover:bg-surface-0/40 ${
                        ats.inspectedEventId === ev.id ? "bg-surface-0/70" : ""
                      }`}
                    >
                      <div class="flex min-w-0 items-center gap-3">
                        <span class={`size-2 shrink-0 rounded-full ${typeDotClass[ev.event_type]}`}></span>
                        <div class="min-w-0">
                          <div
                            class={`truncate text-xs font-semibold text-text ${
                              ev.status === "completed" ? "line-through opacity-60" : ""
                            }`}
                          >
                            {ev.title}
                          </div>
                          <div class="mt-0.5 flex flex-wrap items-center gap-2 text-[0.6875rem] text-subtext-0">
                            <span>{ev.all_day ? "All day" : formatTime(ev.starts_at)}</span>
                            {#if ev.candidate_name}
                              <span>• {ev.candidate_name}</span>
                            {/if}
                            {#if ev.job_title}
                              <span>• {ev.job_title}</span>
                            {/if}
                          </div>
                        </div>
                      </div>
                      <span class={`shrink-0 rounded border px-2 py-0.5 text-[0.625rem] font-medium ${typeBadgeClass[ev.event_type]}`}>
                        {typeLabel[ev.event_type]}
                      </span>
                    </button>
                  {/each}
                </div>
              </div>
            {/each}
          </div>
        {/if}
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
