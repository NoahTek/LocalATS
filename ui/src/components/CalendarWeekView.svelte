<script lang="ts">
  import { BriefcaseBusiness, Building2, UserRound } from "@lucide/svelte";
  import type { CalendarEventItem } from "../lib/api";
  import {
    dateKey,
    formatTime,
    isSameDay,
    typeBadgeClass,
  } from "../lib/calendar-utils";
  import { ats } from "../lib/state.svelte";

  const HOURS = Array.from({ length: 12 }, (_, i) => i + 8); // 08:00 - 19:00

  interface Props {
    weekDays: Date[];
    today: Date;
    eventsByDay: Map<string, CalendarEventItem[]>;
    draggedEventId: number | null;
    dropTargetKey: string | null;
    onOpenNewAt: (day: Date, hour: number) => void;
    onContextMenu: (e: MouseEvent, ev: CalendarEventItem) => void;
    onDragStart: (id: number) => void;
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
        (e) =>
          e.all_day ||
          !e.starts_at ||
          new Date(e.starts_at).getHours() < 8 ||
          new Date(e.starts_at).getHours() > 19
      )}
      <div class="flex min-h-[32px] flex-col gap-1 border-r border-surface-0 p-1 last:border-r-0">
        {#each dayEvents as ev (ev.id)}
          <button
            type="button"
            onclick={(e) => e.stopPropagation()}
            ondblclick={() => ats.openEventTab(ev, { focus: true })}
            oncontextmenu={(e) => onContextMenu(e, ev)}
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
          (e) => !e.all_day && !!e.starts_at && new Date(e.starts_at).getHours() === hour
        )}
        {@const slotKey = `${dateKey(day)}-${hour}`}
        <div
          role="button"
          tabindex="0"
          onclick={() => onOpenNewAt(day, hour)}
          onkeydown={(e) => e.key === "Enter" && onOpenNewAt(day, hour)}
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
              <button
                type="button"
                draggable="true"
                ondragstart={(e) => {
                  e.stopPropagation();
                  onDragStart(ev.id);
                  e.dataTransfer?.setData("text/plain", String(ev.id));
                }}
                ondragend={onDragEnd}
                onclick={(e) => e.stopPropagation()}
                ondblclick={(e) => {
                  e.stopPropagation();
                  ats.openEventTab(ev, { focus: true });
                }}
                oncontextmenu={(e) => onContextMenu(e, ev)}
                class={`w-full cursor-grab rounded border px-1.5 py-0.5 text-left text-[0.6875rem] transition active:cursor-grabbing ${
                  typeBadgeClass[ev.event_type]
                } ${ev.status === "completed" ? "line-through opacity-60" : ""} ${
                  ats.inspectedEventId === ev.id ? "ring-1 ring-blue" : ""
                } ${draggedEventId === ev.id ? "opacity-40" : ""}`}
              >
                <div class="truncate">
                  <span class="font-semibold">{ev.starts_at ? formatTime(ev.starts_at) : "TBD"}</span>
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
