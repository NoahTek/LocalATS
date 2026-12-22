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

  interface Props {
    monthDays: Date[];
    anchorDate: Date;
    today: Date;
    eventsByDay: Map<string, CalendarEventItem[]>;
    draggedEventId: number | null;
    dropTargetKey: string | null;
    onOpenNewAt: (day: Date, hour: number) => void;
    onContextMenu: (e: MouseEvent, ev: CalendarEventItem) => void;
    onDragStart: (id: number) => void;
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
        onclick={() => onOpenNewAt(day, 10)}
        onkeydown={(e) => e.key === "Enter" && onOpenNewAt(day, 10)}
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
                {ev.all_day ? "" : ev.starts_at ? `${formatTime(ev.starts_at)} ` : ""}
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
