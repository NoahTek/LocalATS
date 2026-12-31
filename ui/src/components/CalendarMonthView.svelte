<script lang="ts">
  import type { CalendarEventItem } from "../lib/api";
  import { dateKey, isSameDay } from "../lib/calendar-utils";
  import CalendarEventCard from "./calendar/CalendarEventCard.svelte";
  import CalendarNotesPopover from "./calendar/CalendarNotesPopover.svelte";

  interface Props {
    monthDays: Date[];
    anchorDate: Date;
    today: Date;
    eventsByDay: Map<string, CalendarEventItem[]>;
    draggedEventId: string | null;
    dropTargetKey: string | null;
    onOpenNewAt: (day: Date, hour: number) => void;
    onContextMenu: (e: MouseEvent, ev: CalendarEventItem) => void;
    onDragStart: (id: string) => void;
    onDragEnd: () => void;
    onSetDropTarget: (key: string | null) => void;
    onReschedule: (day: Date) => void;
  }

  let {
    monthDays,
    anchorDate,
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

  const dayLabelFormatter = new Intl.DateTimeFormat(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
    year: "numeric",
  });

  let openNotes = $state<{ event: CalendarEventItem; rect: DOMRect } | null>(null);

  function toggleNotesPopover(ev: CalendarEventItem, anchorEl: HTMLElement) {
    if (openNotes?.event.id === ev.id) {
      openNotes = null;
      return;
    }
    openNotes = { event: ev, rect: anchorEl.getBoundingClientRect() };
  }
</script>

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
        aria-label={`Schedule event on ${dayLabelFormatter.format(day)}`}
        onclick={() => onOpenNewAt(day, 10)}
        onkeydown={(e) => {
          if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
            e.preventDefault();
            onOpenNewAt(day, 10);
          }
        }}
        ondragover={(e) => {
          if (draggedEventId !== null) {
            e.preventDefault();
            onSetDropTarget(cellKey);
          }
        }}
        ondragleave={() => {
          if (dropTargetKey === cellKey) onSetDropTarget(null);
        }}
        ondrop={(e) => {
          e.preventDefault();
          onReschedule(day);
        }}
        class={`min-h-[104px] cursor-pointer border-r border-b border-surface-0 p-1.5 transition hover:bg-surface-0/35 ${
          inMonth ? "bg-mantle" : "bg-crust/45 opacity-45"
        } ${dropTargetKey === cellKey ? "bg-blue/15 ring-1 ring-inset ring-blue" : ""}`}
      >
        <div class="mb-1 flex items-center justify-between">
          <span
            class={`flex size-5 items-center justify-center rounded-full text-[0.6875rem] font-semibold ${
              isToday ? "bg-blue text-on-accent" : inMonth ? "text-text" : "text-subtext-0"
            }`}
          >
            {day.getDate()}
          </span>
        </div>
        <div class="flex flex-col gap-1">
          {#each dayEvents.slice(0, 3) as ev (ev.id)}
            <CalendarEventCard
              {ev}
              draggable={true}
              dragged={draggedEventId === ev.id}
              notesExpanded={openNotes?.event.id === ev.id}
              onDragStart={(e) => {
                openNotes = null;
                onDragStart(ev.id);
                e.dataTransfer?.setData("text/plain", String(ev.id));
              }}
              {onDragEnd}
              {onContextMenu}
              onToggleNotes={(el) => toggleNotesPopover(ev, el)}
            />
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

{#if openNotes}
  <CalendarNotesPopover
    event={openNotes.event}
    anchorRect={openNotes.rect}
    onClose={() => (openNotes = null)}
  />
{/if}
