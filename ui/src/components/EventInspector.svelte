<script lang="ts">
  import {
    BriefcaseBusiness,
    Building2,
    Calendar as CalendarIcon,
    CheckCircle2,
    Clock,
    Download,
    ExternalLink,
    MapPin,
    MoreHorizontal,
    Pencil,
    RotateCcw,
    Trash2,
    UserRound,
  } from "@lucide/svelte";
  import { api, type CalendarEventItem } from "../lib/api";
  import { formatTime, typeBadgeClass, typeLabel } from "../lib/calendar-utils";
  import { isSafeHttpUrl } from "../lib/format";
  import { buildGoogleCalendarUrl, downloadCalendarEventIcs, openExternalUrl } from "../lib/ics";
  import { ats } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";

  const ev = $derived(ats.inspectedEvent);
  let menuOpen = $state(false);
  let confirmDelete = $state(false);
  let menuWrapEl: HTMLDivElement | undefined = $state();

  $effect(() => {
    void ev?.id;
    menuOpen = false;
    confirmDelete = false;
  });

  $effect(() => {
    if (!menuOpen) return;
    function handleWindowClick(e: MouseEvent) {
      if (menuWrapEl && e.target instanceof Node && menuWrapEl.contains(e.target)) return;
      menuOpen = false;
      confirmDelete = false;
    }
    function handleKeydown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        menuOpen = false;
        confirmDelete = false;
      }
    }
    window.addEventListener("click", handleWindowClick);
    window.addEventListener("keydown", handleKeydown, true);
    return () => {
      window.removeEventListener("click", handleWindowClick);
      window.removeEventListener("keydown", handleKeydown, true);
    };
  });

  function formatFullDateTime(item: CalendarEventItem): string {
    if (!item.starts_at) return "To be scheduled • Time TBD";
    const start = new Date(item.starts_at);
    const dateStr = new Intl.DateTimeFormat(undefined, {
      weekday: "short",
      month: "short",
      day: "numeric",
      year: "numeric",
    }).format(start);
    if (item.all_day) return `${dateStr} • All day`;
    const startTime = formatTime(item.starts_at);
    const endTime = item.ends_at ? ` – ${formatTime(item.ends_at)}` : "";
    return `${dateStr} • ${startTime}${endTime}`;
  }

  async function toggleStatus(item: CalendarEventItem) {
    const nextStatus = item.status === "completed" ? "scheduled" : "completed";
    try {
      const updated = await api.updateCalendarEvent(item.id, { status: nextStatus });
      ats.eventCache = { ...ats.eventCache, [updated.id]: updated };
      ats.bumpCalendarRefresh();
    } catch (err) {
      ats.showNotice("error", `Failed to update event: ${String(err)}`);
    }
  }

  async function removeEvent(item: CalendarEventItem) {
    try {
      await api.deleteCalendarEvent(item.id);
      ats.closeEventTab(item.id);
      ats.showNotice("success", "Event deleted.");
      ats.bumpCalendarRefresh();
    } catch (err) {
      ats.showNotice("error", `Failed to delete event: ${String(err)}`);
    }
  }
</script>

{#if !ev}
  <div class="flex flex-1 flex-col items-center justify-center p-6 text-center">
    <CalendarIcon class="mb-2 size-6 text-overlay-0" />
    <div class="text-xs font-medium text-text">No event selected</div>
    <p class="mt-1 text-[0.6875rem] text-subtext-0">
      Click an event in Calendar or Overview to inspect it here.
    </p>
  </div>
{:else}
  <div class="flex flex-1 flex-col overflow-y-auto p-4">
    <div class="flex items-center justify-between gap-2">
      <span class={`rounded border px-2 py-0.5 text-[0.625rem] font-semibold ${typeBadgeClass[ev.event_type]}`}>
        {typeLabel[ev.event_type]}
      </span>
      <span class="rounded bg-surface-0 px-2 py-0.5 text-[0.625rem] capitalize text-subtext-0">
        {ev.status}
      </span>
    </div>

    <h2 class="mt-3 text-sm font-semibold text-text">{ev.title}</h2>

    <div class="mt-2 flex items-start gap-2 text-xs text-subtext-0">
      <Clock class="mt-0.5 size-3.5 shrink-0 text-overlay-0" />
      <span>{formatFullDateTime(ev)}</span>
    </div>

    {#if ev.location}
      <div class="mt-2 flex items-start gap-2 text-xs text-subtext-0">
        <MapPin class="mt-0.5 size-3.5 shrink-0 text-overlay-0" />
        {#if isSafeHttpUrl(ev.location)}
          <a
            href={ev.location}
            target="_blank"
            rel="noopener noreferrer"
            class="break-all text-blue hover:underline"
          >
            {ev.location}
          </a>
        {:else}
          <span class="break-words">{ev.location}</span>
        {/if}
      </div>
    {/if}

    {#if ev.candidate_profile_id || ev.job_id || ev.client_id}
      <div class="mt-4 space-y-1.5 border-t border-surface-0 pt-3">
        <div class="text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
          Linked Records
        </div>
        {#if ev.candidate_profile_id}
          <button
            type="button"
            onclick={() => void ats.openCandidateTab(ev.candidate_profile_id!, { focus: true })}
            class="flex w-full cursor-pointer items-center gap-2 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-left text-xs text-text transition hover:border-blue"
          >
            <UserRound class="size-3.5 shrink-0 text-blue" />
            <span class="truncate">{ev.candidate_name ?? `Candidate #${ev.candidate_profile_id}`}</span>
          </button>
        {/if}
        {#if ev.job_id}
          <button
            type="button"
            onclick={() => void ats.openJobTab(ev.job_id!, { focus: true })}
            class="flex w-full cursor-pointer items-center gap-2 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-left text-xs text-text transition hover:border-blue"
          >
            <BriefcaseBusiness class="size-3.5 shrink-0 text-mauve" />
            <span class="truncate">{ev.job_title ?? `Job #${ev.job_id}`}</span>
          </button>
        {/if}
        {#if ev.client_id}
          <button
            type="button"
            onclick={() => void ats.openClientTab(ev.client_id!, { focus: true })}
            class="flex w-full cursor-pointer items-center gap-2 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-left text-xs text-text transition hover:border-blue"
          >
            <Building2 class="size-3.5 shrink-0 text-peach" />
            <span class="truncate">{ev.client_name ?? `Client #${ev.client_id}`}</span>
          </button>
        {/if}
      </div>
    {/if}

    <div class="mt-4 border-t border-surface-0 pt-3">
      <div class="mb-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
        Description
      </div>
      {#if ev.description}
        <p class="whitespace-pre-wrap [overflow-wrap:anywhere] text-xs text-subtext-0">{ev.description}</p>
      {:else}
        <p class="text-xs text-overlay-0">No description</p>
      {/if}
    </div>

    <div class="mt-4 border-t border-surface-0 pt-3">
      <NotesLog
        entityKey={`event-${ev.id}`}
        notes={ats.eventNotesCache[ev.id] ?? []}
        placeholder="Add an event note (feedback, outcome, follow-up)..."
        enablePinning={true}
        onAdd={(content, _appId, pinned) => ats.addEventNote(ev.id, content, pinned)}
        onUpdate={(noteId, content, _appId, pinned) => ats.updateEventNote(ev.id, noteId, content, pinned)}
        onDelete={(noteId) => ats.deleteEventNote(ev.id, noteId)}
      />
    </div>

    <div class="mt-auto flex items-center gap-2 border-t border-surface-0 pt-4">
      {#if ev.status !== "unscheduled"}
        <button
          type="button"
          onclick={() => void toggleStatus(ev)}
          class={`inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md px-3 py-1.5 text-xs transition ${
            ev.status === "completed"
              ? "border border-surface-1 bg-base font-medium text-text hover:border-green hover:text-green"
              : "bg-green font-bold text-on-accent hover:brightness-110"
          }`}
        >
          {#if ev.status === "completed"}
            <RotateCcw class="size-3.5" />
            <span>Reopen</span>
          {:else}
            <CheckCircle2 class="size-3.5" />
            <span>Mark Done</span>
          {/if}
        </button>

        <button
          type="button"
          onclick={() => ats.openCalendarEventModal({ event: ev })}
          class="inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue"
        >
          <Pencil class="size-3.5" />
          <span>Edit</span>
        </button>
      {:else}
        <button
          type="button"
          onclick={() => ats.openCalendarEventModal({ event: ev })}
          class="inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110"
        >
          <Pencil class="size-3.5" />
          <span>Schedule</span>
        </button>
      {/if}

      <div class="relative shrink-0" bind:this={menuWrapEl}>
        <button
          type="button"
          onclick={(e) => {
            e.stopPropagation();
            menuOpen = !menuOpen;
            if (!menuOpen) confirmDelete = false;
          }}
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          aria-label="More event actions"
          title="More actions"
          class="inline-flex size-[30px] cursor-pointer items-center justify-center rounded-md border border-surface-1 bg-base text-subtext-0 transition hover:border-surface-2 hover:text-text"
        >
          <MoreHorizontal class="size-4" />
        </button>

        {#if menuOpen}
          <div
            role="menu"
            class="absolute right-0 bottom-full z-40 mb-1.5 w-48 rounded-md border border-surface-1 bg-mantle p-1 shadow-xl"
          >
            {#if ev.starts_at}
              <button
                type="button"
                role="menuitem"
                onclick={() => {
                  menuOpen = false;
                  downloadCalendarEventIcs(ev);
                }}
                class="flex w-full cursor-pointer items-center gap-2 rounded px-2.5 py-1.5 text-left text-xs font-medium text-text transition hover:bg-surface-0"
              >
                <Download class="size-3.5 text-subtext-0" />
                <span>Export .ics</span>
              </button>

              <button
                type="button"
                role="menuitem"
                onclick={() => {
                  menuOpen = false;
                  void openExternalUrl(buildGoogleCalendarUrl(ev));
                }}
                class="flex w-full cursor-pointer items-center gap-2 rounded px-2.5 py-1.5 text-left text-xs font-medium text-text transition hover:bg-surface-0"
              >
                <ExternalLink class="size-3.5 text-subtext-0" />
                <span>Add to Google Calendar</span>
              </button>

              <div class="my-1 h-px bg-surface-0"></div>
            {/if}

            {#if confirmDelete}
              <button
                type="button"
                role="menuitem"
                onclick={() => {
                  menuOpen = false;
                  void removeEvent(ev);
                }}
                class="flex w-full cursor-pointer items-center gap-2 rounded bg-red px-2.5 py-1.5 text-left text-xs font-semibold text-on-accent transition hover:brightness-110"
              >
                <Trash2 class="size-3.5" />
                <span>Confirm Delete?</span>
              </button>
            {:else}
              <button
                type="button"
                role="menuitem"
                onclick={() => (confirmDelete = true)}
                class="flex w-full cursor-pointer items-center gap-2 rounded px-2.5 py-1.5 text-left text-xs font-medium text-red transition hover:bg-red/10"
              >
                <Trash2 class="size-3.5" />
                <span>Delete</span>
              </button>
            {/if}
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}
