<script lang="ts">
  import {
    BriefcaseBusiness,
    Building2,
    ChevronDown,
    ChevronUp,
    Clock,
    GripVertical,
    StickyNote,
    UserRound,
  } from "@lucide/svelte";
  import type { CalendarEventItem } from "../../lib/api";
  import { getEventNoteCount, typeBadgeClass, typeDotClass } from "../../lib/calendar-utils";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    events: CalendarEventItem[];
    draggedEventId: string | null;
    onDragStart: (id: string) => void;
    onDragEnd: () => void;
    onContextMenu: (e: MouseEvent, ev: CalendarEventItem) => void;
  }

  let { events, draggedEventId, onDragStart, onDragEnd, onContextMenu }: Props = $props();

  const collapsed = $derived(ats.unscheduledPanelCollapsed);
</script>

{#if events.length > 0}
  <section
    aria-label="To be scheduled"
    class={`order-first flex shrink-0 flex-col overflow-hidden rounded-lg border border-surface-0 bg-mantle ${
      collapsed
        ? ""
        : "max-h-[40%] @5xl:order-last @5xl:max-h-none @5xl:w-[260px] @6xl:w-[280px]"
    }`}
  >
    <div
      class={`flex items-center justify-between gap-2 bg-base px-3.5 ${
        collapsed ? "py-2" : "border-b border-surface-0 py-2.5"
      }`}
    >
      <div class="min-w-0">
        <div class="flex items-center gap-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
          <Clock class="size-3.5 shrink-0 text-yellow" />
          <span class="truncate">To be scheduled ({events.length})</span>
        </div>
        {#if !collapsed}
          <p class="mt-0.5 text-[0.625rem] leading-tight text-subtext-0">
            Drag onto the calendar or double-click to set a time
          </p>
        {/if}
      </div>

      <button
        type="button"
        onclick={() => ats.toggleUnscheduledPanel()}
        class="shrink-0 cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
        title={collapsed ? "Expand to be scheduled" : "Collapse to be scheduled"}
        aria-label={collapsed ? "Expand to be scheduled" : "Collapse to be scheduled"}
        aria-expanded={!collapsed}
      >
        {#if collapsed}
          <ChevronDown class="size-4" />
        {:else}
          <ChevronUp class="size-4" />
        {/if}
      </button>
    </div>

    {#if !collapsed}
      <div class="flex min-h-0 flex-1 flex-wrap content-start gap-2 overflow-y-auto p-2.5 @5xl:flex-col @5xl:flex-nowrap">
        {#each events as ev (ev.id)}
          {@const noteCount = getEventNoteCount(ev, ats.eventNotesCache)}
          <button
            type="button"
            draggable="true"
            ondragstart={(e) => {
              e.stopPropagation();
              onDragStart(ev.id);
              e.dataTransfer?.setData("text/plain", String(ev.id));
            }}
            ondragend={() => onDragEnd()}
            onclick={() => ats.openEventTab(ev, { focus: true })}
            ondblclick={() => ats.openEventTab(ev, { focus: true })}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                ats.openEventTab(ev, { focus: true });
              }
            }}
            oncontextmenu={(e) => onContextMenu(e, ev)}
            class={`group inline-flex max-w-xs cursor-grab items-start gap-1.5 rounded-md border border-dashed px-2 py-1.5 text-left text-[0.6875rem] transition active:cursor-grabbing @5xl:flex @5xl:w-full @5xl:max-w-none @5xl:px-2.5 @5xl:py-2 ${
              typeBadgeClass[ev.event_type]
            } ${ats.inspectedEventId === ev.id ? "ring-1 ring-blue" : ""} ${
              draggedEventId === ev.id ? "opacity-40" : "hover:brightness-110"
            }`}
          >
            <GripVertical
              class="mt-0.5 size-3 shrink-0 opacity-40 transition group-hover:opacity-80"
            />
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-1.5">
                <span
                  class={`size-1.5 shrink-0 rounded-full ${typeDotClass[ev.event_type]}`}
                  aria-hidden="true"
                ></span>
                <span class="truncate font-semibold leading-snug" title={ev.title}>
                  {ev.title}
                </span>
                {#if noteCount > 0}
                  <span
                    class="ml-auto inline-flex shrink-0 items-center gap-0.5 rounded border border-current/30 px-1 py-0 text-[0.5625rem] font-semibold leading-tight tabular-nums opacity-85"
                    title={`${noteCount} note${noteCount === 1 ? "" : "s"}`}
                  >
                    <StickyNote class="size-2.5 shrink-0" />
                    {noteCount}
                  </span>
                {/if}
              </div>

              <!-- Compact inline candidate on narrow strip -->
              {#if ev.candidate_name}
                <div class="mt-0.5 flex items-center gap-1 truncate text-[0.625rem] opacity-80 @5xl:hidden">
                  <UserRound class="size-2.5 shrink-0" />
                  <span class="max-w-[140px] truncate">{ev.candidate_name}</span>
                </div>
              {/if}

              <!-- Full metadata stack on vertical rail -->
              {#if ev.candidate_name || ev.job_title || ev.client_name}
                <div class="mt-1 hidden flex-col gap-0.5 @5xl:flex">
                  {#if ev.candidate_name}
                    <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-85">
                      <UserRound class="size-2.5 shrink-0" />
                      <span class="truncate">{ev.candidate_name}</span>
                    </div>
                  {/if}
                  {#if ev.job_title}
                    <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-75">
                      <BriefcaseBusiness class="size-2.5 shrink-0" />
                      <span class="truncate">{ev.job_title}</span>
                    </div>
                  {/if}
                  {#if ev.client_name}
                    <div class="flex items-center gap-1 truncate text-[0.625rem] opacity-75">
                      <Building2 class="size-2.5 shrink-0" />
                      <span class="truncate">{ev.client_name}</span>
                    </div>
                  {/if}
                </div>
              {/if}
            </div>
          </button>
        {/each}
      </div>
    {/if}
  </section>
{/if}
