<script lang="ts">
  import type { CalendarEventItem } from "../lib/api";
  import { dateKey, isSameDay } from "../lib/calendar-utils";
  import CalendarEventCard from "./calendar/CalendarEventCard.svelte";

  const HOURS = Array.from({ length: 12 }, (_, i) => i + 8); // 08:00 - 19:00
  const shortWeekdayFormatter = new Intl.DateTimeFormat(undefined, { weekday: "short" });
  const slotDayFormatter = new Intl.DateTimeFormat(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
  });

  interface Props {
    weekDays: Date[];
    today: Date;
    eventsByDay: Map<string, CalendarEventItem[]>;
    draggedEventId: string | null;
    dropTargetKey: string | null;
    onOpenNewAt: (day: Date, hour: number) => void;
    onContextMenu: (e: MouseEvent, ev: CalendarEventItem) => void;
    onDragStart: (id: string) => void;
    onDragEnd: () => void;
    onSetDropTarget: (key: string | null) => void;
    onReschedule: (day: Date, hour: number) => void;
  }

  let {
    weekDays,
    today,
    eventsByDay,
    draggedEventId,
    dropTargetKey,
    onOpenNewAt,
    onContextMenu,
    onDragStart,
    onDragEnd,
    onSetDropTarget,
    onReschedule,
  }: Props = $props();

  let expandedNoteIds = $state<Record<string, boolean>>({});

  function toggleInlineNotes(ev: CalendarEventItem) {
    const next = !expandedNoteIds[ev.id];
    expandedNoteIds = { ...expandedNoteIds, [ev.id]: next };
  }
</script>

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
        onclick={() => onOpenNewAt(day, 10)}
        class="flex cursor-pointer flex-col items-center border-r border-surface-0 px-2 py-2 text-center transition last:border-r-0 hover:bg-surface-0/50"
        title="Click to schedule event on this day"
      >
        <span class="text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
          {shortWeekdayFormatter.format(day)}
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
        (e) =>
          e.all_day ||
          !e.starts_at ||
          new Date(e.starts_at).getHours() < 8 ||
          new Date(e.starts_at).getHours() > 19
      )}
      <div class="flex min-h-[32px] flex-col gap-1 border-r border-surface-0 p-1 last:border-r-0">
        {#each dayEvents as ev (ev.id)}
          <CalendarEventCard
            {ev}
            showTimeLabel={!ev.all_day}
            inlineNotes={true}
            notesExpanded={Boolean(expandedNoteIds[ev.id])}
            {onContextMenu}
            onToggleNotes={() => toggleInlineNotes(ev)}
          />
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
          (e) => !e.all_day && !!e.starts_at && new Date(e.starts_at).getHours() === hour
        )}
        {@const slotKey = `${dateKey(day)}-${hour}`}
        <div
          role="button"
          tabindex="0"
          aria-label={`Schedule event on ${slotDayFormatter.format(day)} at ${String(hour).padStart(2, "0")}:00`}
          onclick={() => onOpenNewAt(day, hour)}
          onkeydown={(e) => {
            if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
              e.preventDefault();
              onOpenNewAt(day, hour);
            }
          }}
          ondragover={(e) => {
            if (draggedEventId !== null) {
              e.preventDefault();
              onSetDropTarget(slotKey);
            }
          }}
          ondragleave={() => {
            if (dropTargetKey === slotKey) onSetDropTarget(null);
          }}
          ondrop={(e) => {
            e.preventDefault();
            onReschedule(day, hour);
          }}
          class={`min-h-[44px] cursor-pointer border-r border-surface-0/70 p-1 transition last:border-r-0 hover:bg-surface-0/40 ${
            dropTargetKey === slotKey ? "bg-blue/15 ring-1 ring-inset ring-blue" : ""
          }`}
        >
          <div class="flex flex-col gap-1">
            {#each slotEvents as ev (ev.id)}
              <CalendarEventCard
                {ev}
                draggable={true}
                dragged={draggedEventId === ev.id}
                inlineNotes={true}
                notesExpanded={Boolean(expandedNoteIds[ev.id])}
                onDragStart={(e) => {
                  onDragStart(ev.id);
                  e.dataTransfer?.setData("text/plain", String(ev.id));
                }}
                {onDragEnd}
                {onContextMenu}
                onToggleNotes={() => toggleInlineNotes(ev)}
              />
            {/each}
          </div>
        </div>
      {/each}
    </div>
  {/each}
</div>
