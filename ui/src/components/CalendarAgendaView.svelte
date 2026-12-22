<script lang="ts">
  import { Calendar as CalendarIcon, Plus } from "@lucide/svelte";
  import CardNotesPreview from "./CardNotesPreview.svelte";
  import EntityCard from "./EntityCard.svelte";
  import { api, type CalendarEventItem } from "../lib/api";
  import {
    formatTime,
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

  $effect(() => {
    if (!showNotes) return;
    const ids = agendaGroups.flatMap((g) => g.items.map((ev) => ev.id));
    for (const id of ids) {
      if (!(id in ats.eventNotesCache)) {
        void api.listEventNotes(id).then((notes) => {
          ats.eventNotesCache = { ...ats.eventNotesCache, [id]: notes };
        });
      }
    }
  });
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
            <EntityCard
              selected={ats.inspectedEventId === ev.id}
              ondblclick={() => ats.openEventTab(ev, { focus: true })}
              oncontextmenu={(e) => onContextMenu(e, ev)}
              class="flex w-full items-center justify-between gap-3"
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
                    <span>{ev.all_day ? "All day" : ev.starts_at ? formatTime(ev.starts_at) : "Time TBD"}</span>
                    {#if ev.candidate_name}
                      <span>• {ev.candidate_name}</span>
                    {/if}
                    {#if ev.job_title}
                      <span>• {ev.job_title}</span>
                    {/if}
                  </div>
                  {#if ev.description?.trim()}
                    <p class="mt-1.5 line-clamp-2 text-[0.6875rem] leading-relaxed text-subtext-1">
                      {ev.description}
                    </p>
                  {/if}
                  {#if showNotes}
                    <CardNotesPreview
                      notes={ats.eventNotesCache[ev.id] ?? []}
                      onNoteClick={(noteId) => {
                        ats.pendingScrollToNoteId = noteId;
                        ats.openEventTab(ev, { focus: true });
                      }}
                    />
                  {/if}
                </div>
              </div>
              <span class={`shrink-0 rounded border px-2 py-0.5 text-[0.625rem] font-medium ${typeBadgeClass[ev.event_type]}`}>
                {typeLabel[ev.event_type]}
              </span>
            </EntityCard>
          {/each}
        </div>
      </div>
    {/each}
  </div>
{/if}
