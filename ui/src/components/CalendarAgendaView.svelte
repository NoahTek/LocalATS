<script lang="ts">
  import { untrack } from "svelte";
  import { Calendar as CalendarIcon, ChevronDown, Pin, Plus, StickyNote } from "@lucide/svelte";
  import CardNotesPreview from "./CardNotesPreview.svelte";
  import EntityCard from "./EntityCard.svelte";
  import type { CalendarEventItem } from "../lib/api";
  import {
    formatTime,
    getEventNoteCount,
    selectPreviewNotes,
    typeBadgeClass,
    typeDotClass,
    typeLabel,
  } from "../lib/calendar-utils";
  import { ats } from "../lib/state.svelte";

  interface Props {
    agendaGroups: { key: string; date: Date; items: CalendarEventItem[] }[];
    showNotes?: boolean;
    onContextMenu: (e: MouseEvent, ev: CalendarEventItem) => void;
  }

  let { agendaGroups, showNotes = false, onContextMenu }: Props = $props();

  let expandedNoteIds = $state<Record<string, boolean>>({});
  let notesFailedIds = $state<Record<string, boolean>>({});

  async function loadNotesForEvent(id: string) {
    if (notesFailedIds[id]) {
      notesFailedIds = { ...notesFailedIds, [id]: false };
    }
    try {
      await ats.loadEventNotes(id);
      if (!(id in ats.eventNotesCache)) {
        notesFailedIds = { ...notesFailedIds, [id]: true };
      }
    } catch {
      notesFailedIds = { ...notesFailedIds, [id]: true };
    }
  }

  $effect(() => {
    if (!showNotes) return;
    const ids = agendaGroups.flatMap((g) => g.items.map((ev) => ev.id));
    for (const id of ids) {
      if (!(id in ats.eventNotesCache)) {
        untrack(() => {
          void loadNotesForEvent(id);
        });
      }
    }
  });

  function toggleEventNotes(ev: CalendarEventItem) {
    const next = !expandedNoteIds[ev.id];
    expandedNoteIds = { ...expandedNoteIds, [ev.id]: next };
    if (next && !(ev.id in ats.eventNotesCache)) {
      void loadNotesForEvent(ev.id);
    }
  }
</script>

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
        <div class="space-y-2 p-3">
          {#each group.items as ev (ev.id)}
            {@const noteCount = getEventNoteCount(ev, ats.eventNotesCache)}
            {@const isExpanded = Boolean(expandedNoteIds[ev.id])}
            {@const cachedNotes = ats.eventNotesCache[ev.id]}
            {@const preview = cachedNotes ? selectPreviewNotes(cachedNotes) : null}
            <EntityCard
              selected={ats.inspectedEventId === ev.id}
              ondblclick={() => ats.openEventTab(ev, { focus: true })}
              oncontextmenu={(e) => onContextMenu(e, ev)}
              class="w-full"
            >
              <div class="flex items-start justify-between gap-3">
                <div class="flex min-w-0 items-start gap-3">
                  <span class={`mt-1.5 size-2 shrink-0 rounded-full ${typeDotClass[ev.event_type]}`}></span>
                  <div class="min-w-0">
                    <div class="text-[0.6875rem] font-semibold tabular-nums text-subtext-0">
                      {ev.all_day ? "All day" : ev.starts_at ? formatTime(ev.starts_at) : "Time TBD"}
                    </div>
                    <div
                      class={`mt-0.5 truncate text-xs font-semibold text-text ${
                        ev.status === "completed" ? "line-through opacity-60" : ""
                      }`}
                    >
                      {ev.title}
                    </div>
                    {#if ev.candidate_name || ev.job_title}
                      <div class="mt-0.5 flex flex-wrap items-center gap-2 text-[0.6875rem] text-subtext-0">
                        {#if ev.candidate_name}
                          <span>{ev.candidate_name}</span>
                        {/if}
                        {#if ev.candidate_name && ev.job_title}
                          <span>•</span>
                        {/if}
                        {#if ev.job_title}
                          <span>{ev.job_title}</span>
                        {/if}
                      </div>
                    {/if}
                    {#if ev.description?.trim()}
                      <p class="mt-1.5 line-clamp-2 text-[0.6875rem] leading-relaxed text-subtext-1">
                        {ev.description}
                      </p>
                    {/if}
                  </div>
                </div>
                <div class="flex shrink-0 items-center gap-2">
                  {#if noteCount > 0 && !showNotes}
                    <button
                      type="button"
                      aria-expanded={isExpanded}
                      aria-label={`${isExpanded ? "Hide" : "Show"} notes (${noteCount})`}
                      onclick={(e) => {
                        e.stopPropagation();
                        toggleEventNotes(ev);
                      }}
                      ondblclick={(e) => e.stopPropagation()}
                      class="inline-flex cursor-pointer items-center gap-1 rounded border border-surface-1 bg-base px-2 py-0.5 text-[0.625rem] font-medium text-subtext-1 transition hover:border-blue hover:text-text"
                    >
                      <StickyNote class="size-2.5" />
                      <span class="tabular-nums">{noteCount}</span>
                      <ChevronDown class={`size-2.5 transition-transform ${isExpanded ? "rotate-180" : ""}`} />
                    </button>
                  {/if}
                  <span class={`rounded border px-2 py-0.5 text-[0.625rem] font-medium ${typeBadgeClass[ev.event_type]}`}>
                    {typeLabel[ev.event_type]}
                  </span>
                </div>
              </div>

              {#if showNotes}
                <div class="pl-5">
                  {#if notesFailedIds[ev.id]}
                    <div class="mt-2 flex items-center justify-between gap-1 text-[0.6875rem] text-red">
                      <span>Failed to load notes.</span>
                      <button
                        type="button"
                        onclick={(e) => {
                          e.stopPropagation();
                          void loadNotesForEvent(ev.id);
                        }}
                        ondblclick={(e) => e.stopPropagation()}
                        class="shrink-0 cursor-pointer font-semibold text-blue hover:underline"
                      >
                        Retry
                      </button>
                    </div>
                  {:else}
                    <CardNotesPreview
                      notes={cachedNotes ?? []}
                      onNoteClick={(noteId) => {
                        ats.pendingScrollToNoteId = noteId;
                        ats.openEventTab(ev, { focus: true });
                      }}
                    />
                  {/if}
                </div>
              {:else if isExpanded}
                <div
                  class="mt-2 space-y-1.5 border-t border-surface-0 pl-5 pt-2"
                  role="presentation"
                  onclick={(e) => e.stopPropagation()}
                  ondblclick={(e) => e.stopPropagation()}
                >
                  {#if notesFailedIds[ev.id]}
                    <div class="flex items-center justify-between gap-1 text-[0.6875rem] text-red">
                      <span>Failed to load notes.</span>
                      <button
                        type="button"
                        onclick={() => void loadNotesForEvent(ev.id)}
                        class="shrink-0 cursor-pointer font-semibold text-blue hover:underline"
                      >
                        Retry
                      </button>
                    </div>
                  {:else if cachedNotes === undefined}
                    <div class="text-[0.6875rem] text-subtext-0">Loading notes...</div>
                  {:else if preview && (preview.pinned.length > 0 || preview.latest)}
                    {#each preview.pinned as note (note.id)}
                      <button
                        type="button"
                        onclick={() => {
                          ats.pendingScrollToNoteId = note.id;
                          ats.openEventTab(ev, { focus: true });
                        }}
                        class="block w-full cursor-pointer rounded border border-amber/40 bg-amber/5 px-2.5 py-1.5 text-left text-[0.6875rem] transition hover:border-amber"
                      >
                        <div class="mb-0.5 inline-flex items-center gap-1 text-[0.625rem] font-semibold tracking-wider text-amber uppercase">
                          <Pin class="size-2.5" />
                          <span>Pinned</span>
                        </div>
                        <p class="line-clamp-2 whitespace-pre-wrap [overflow-wrap:anywhere] text-subtext-1">
                          {note.content}
                        </p>
                      </button>
                    {/each}
                    {#if preview.latest}
                      <button
                        type="button"
                        onclick={() => {
                          ats.pendingScrollToNoteId = preview.latest!.id;
                          ats.openEventTab(ev, { focus: true });
                        }}
                        class="block w-full cursor-pointer rounded border border-surface-0 bg-base px-2.5 py-1.5 text-left text-[0.6875rem] transition hover:border-blue/60"
                      >
                        <div class="mb-0.5 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
                          Most recent
                        </div>
                        <p class="line-clamp-2 whitespace-pre-wrap [overflow-wrap:anywhere] text-subtext-1">
                          {preview.latest.content}
                        </p>
                      </button>
                    {/if}
                    <div class="flex items-center justify-between pt-0.5 text-[0.625rem]">
                      {#if preview.hiddenCount > 0}
                        <span class="text-overlay-0">+{preview.hiddenCount} older</span>
                      {:else}
                        <span></span>
                      {/if}
                      <button
                        type="button"
                        onclick={() => ats.openEventTab(ev, { focus: true })}
                        class="cursor-pointer font-semibold text-blue hover:underline"
                      >
                        View all in Inspector →
                      </button>
                    </div>
                  {/if}
                </div>
              {/if}
            </EntityCard>
          {/each}
        </div>
      </div>
    {/each}
  </div>
{/if}
