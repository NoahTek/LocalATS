<script lang="ts">
  import {
    BriefcaseBusiness,
    Building2,
    ChevronDown,
    Pin,
    StickyNote,
    UserRound,
  } from "@lucide/svelte";
  import type { CalendarEventItem } from "../../lib/api";
  import {
    formatTime,
    getEventNoteCount,
    selectPreviewNotes,
    typeBadgeClass,
  } from "../../lib/calendar-utils";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    ev: CalendarEventItem;
    draggable?: boolean;
    dragged?: boolean;
    showTimeLabel?: boolean;
    notesExpanded?: boolean;
    inlineNotes?: boolean;
    onDragStart?: (e: DragEvent) => void;
    onDragEnd?: () => void;
    onContextMenu: (e: MouseEvent, ev: CalendarEventItem) => void;
    onToggleNotes: (anchorEl: HTMLElement) => void;
  }

  let {
    ev,
    draggable = false,
    dragged = false,
    showTimeLabel = true,
    notesExpanded = false,
    inlineNotes = false,
    onDragStart,
    onDragEnd,
    onContextMenu,
    onToggleNotes,
  }: Props = $props();

  const noteCount = $derived(getEventNoteCount(ev, ats.eventNotesCache));
  const cachedNotes = $derived(ats.eventNotesCache[ev.id]);
  let notesLoadFailed = $state(false);
  let retryCount = $state(0);
  const isLoadingNotes = $derived(
    inlineNotes && notesExpanded && cachedNotes === undefined && !notesLoadFailed
  );
  const preview = $derived(cachedNotes ? selectPreviewNotes(cachedNotes) : null);

  $effect(() => {
    const id = ev.id;
    void retryCount;
    if (!inlineNotes || !notesExpanded || cachedNotes !== undefined) {
      notesLoadFailed = false;
      return;
    }
    let cancelled = false;
    notesLoadFailed = false;
    void (async () => {
      try {
        await ats.loadEventNotes(id);
        if (!cancelled && !(id in ats.eventNotesCache)) {
          notesLoadFailed = true;
        }
      } catch {
        if (!cancelled) notesLoadFailed = true;
      }
    })();
    return () => {
      cancelled = true;
    };
  });

  const timeText = $derived(
    ev.all_day ? "All day" : ev.starts_at ? formatTime(ev.starts_at) : "TBD"
  );

  function openNoteInInspector(e: MouseEvent, noteId: string | null) {
    e.stopPropagation();
    ats.pendingScrollToNoteId = noteId;
    ats.openEventTab(ev, { focus: true });
  }
</script>

<div
  {draggable}
  role="group"
  aria-label={ev.title}
  ondragstart={(e) => {
    e.stopPropagation();
    onDragStart?.(e);
  }}
  ondragend={() => onDragEnd?.()}
  oncontextmenu={(e) => onContextMenu(e, ev)}
  class={`w-full rounded border px-2 py-1.5 text-left text-[0.6875rem] transition ${
    draggable ? "cursor-grab active:cursor-grabbing" : "cursor-pointer"
  } ${typeBadgeClass[ev.event_type]} ${
    ev.status === "completed" ? "opacity-65" : ""
  } ${ats.inspectedEventId === ev.id ? "ring-1 ring-blue" : ""} ${
    dragged ? "opacity-40" : ""
  }`}
>
  <div class="flex items-start justify-between gap-1">
    <div
      role="button"
      tabindex="0"
      onclick={(e) => {
        e.stopPropagation();
        ats.openEventTab(ev, { focus: true });
      }}
      ondblclick={(e) => e.stopPropagation()}
      onkeydown={(e) => {
        if ((e.key === "Enter" || e.key === " ") && e.target === e.currentTarget) {
          e.preventDefault();
          e.stopPropagation();
          ats.openEventTab(ev, { focus: true });
        }
      }}
      class="min-w-0 flex-1 rounded focus:outline-none focus-visible:ring-1 focus-visible:ring-blue"
    >
      {#if showTimeLabel}
        <span class="block truncate text-[0.625rem] font-semibold tabular-nums opacity-90">
          {timeText}
        </span>
      {:else}
        <span class="block truncate text-[0.625rem] font-semibold opacity-75">
          {ev.all_day ? "All day" : ""}
        </span>
      {/if}

      <div
        title={ev.title}
        class={`mt-0.5 truncate text-[0.6875rem] font-semibold leading-snug ${
          ev.status === "completed" ? "line-through" : ""
        }`}
      >
        {ev.title}
      </div>

      {#if ev.candidate_name || ev.job_title || ev.client_name}
        <div class="mt-0.5 flex flex-col gap-0.5">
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
        </div>
      {/if}
    </div>

    {#if noteCount > 0}
      <button
        type="button"
        draggable="false"
        aria-expanded={notesExpanded}
        aria-label={`${notesExpanded ? "Hide" : "Show"} notes (${noteCount})`}
        title={`${noteCount} note${noteCount === 1 ? "" : "s"}`}
        onmousedown={(e) => e.stopPropagation()}
        ondragstart={(e) => {
          e.preventDefault();
          e.stopPropagation();
        }}
        ondblclick={(e) => e.stopPropagation()}
        onclick={(e) => {
          e.stopPropagation();
          onToggleNotes(e.currentTarget);
        }}
        class="inline-flex shrink-0 cursor-pointer items-center gap-0.5 rounded border border-current/35 px-1 py-0 text-[0.625rem] font-semibold leading-tight transition hover:bg-base/40"
      >
        <StickyNote class="size-2.5 shrink-0" />
        <span class="tabular-nums">{noteCount}</span>
        <ChevronDown
          class={`size-2.5 shrink-0 transition-transform ${notesExpanded ? "rotate-180" : ""}`}
        />
      </button>
    {/if}
  </div>

  {#if inlineNotes && notesExpanded}
    <div
      class="mt-1.5 space-y-1.5 border-t border-current/20 pt-1.5 text-text"
      role="presentation"
      onclick={(e) => e.stopPropagation()}
      ondblclick={(e) => e.stopPropagation()}
    >
      {#if notesLoadFailed}
        <div class="flex items-center justify-between gap-1 text-[0.625rem] text-red">
          <span>Failed to load notes.</span>
          <button
            type="button"
            onclick={(e) => {
              e.stopPropagation();
              notesLoadFailed = false;
              retryCount += 1;
            }}
            class="shrink-0 cursor-pointer font-semibold text-blue hover:underline"
          >
            Retry
          </button>
        </div>
      {:else if isLoadingNotes}
        <div class="text-[0.625rem] text-subtext-0">Loading notes...</div>
      {:else if preview && (preview.pinned.length > 0 || preview.latest)}
        {#each preview.pinned as note (note.id)}
          <button
            type="button"
            onclick={(e) => openNoteInInspector(e, note.id)}
            class="block w-full cursor-pointer rounded border border-amber/40 bg-amber/10 px-1.5 py-1 text-left text-[0.625rem] transition hover:border-amber"
          >
            <div class="mb-0.5 inline-flex items-center gap-0.5 text-[0.5625rem] font-semibold tracking-wider text-amber uppercase">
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
            onclick={(e) => openNoteInInspector(e, preview.latest!.id)}
            class="block w-full cursor-pointer rounded border border-surface-1 bg-base/80 px-1.5 py-1 text-left text-[0.625rem] transition hover:border-blue/60"
          >
            <div class="mb-0.5 text-[0.5625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Most recent
            </div>
            <p class="line-clamp-2 whitespace-pre-wrap [overflow-wrap:anywhere] text-subtext-1">
              {preview.latest.content}
            </p>
          </button>
        {/if}

        <div class="flex items-center justify-between gap-1 pt-0.5 text-[0.625rem]">
          {#if preview.hiddenCount > 0}
            <span class="text-overlay-0">+{preview.hiddenCount} older</span>
          {:else}
            <span></span>
          {/if}
          <button
            type="button"
            onclick={(e) => openNoteInInspector(e, null)}
            class="cursor-pointer font-semibold text-blue hover:underline"
          >
            View all in Inspector →
          </button>
        </div>
      {:else}
        <div class="text-[0.625rem] text-subtext-0">No notes yet.</div>
      {/if}
    </div>
  {/if}
</div>
