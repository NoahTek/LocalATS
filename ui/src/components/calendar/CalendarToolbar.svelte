<script lang="ts" module>
  export type CalendarViewMode = "week" | "month" | "agenda";
</script>

<script lang="ts">
  import { ChevronLeft, ChevronRight, Download, Plus } from "@lucide/svelte";

  interface Props {
    periodTitle: string;
    viewMode: CalendarViewMode;
    showAgendaNotes: boolean;
    visibleEventCount: number;
    onShiftPeriod: (delta: number) => void;
    onToday: () => void;
    onViewModeChange: (mode: CalendarViewMode) => void;
    onToggleAgendaNotes: (checked: boolean) => void;
    onExportIcs: () => void;
    onNewEvent: () => void;
  }

  let {
    periodTitle,
    viewMode,
    showAgendaNotes,
    visibleEventCount,
    onShiftPeriod,
    onToday,
    onViewModeChange,
    onToggleAgendaNotes,
    onExportIcs,
    onNewEvent,
  }: Props = $props();
</script>

<div class="flex flex-wrap items-center justify-between gap-3 border-b border-surface-0 bg-mantle px-5 py-3">
  <div class="flex items-center gap-2">
    <div class="flex items-center rounded-md border border-surface-1 bg-base p-0.5">
      <button
        type="button"
        onclick={() => onShiftPeriod(-1)}
        class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
        aria-label="Previous period"
      >
        <ChevronLeft class="size-4" />
      </button>
      <button
        type="button"
        onclick={onToday}
        class="cursor-pointer rounded px-2.5 py-1 text-xs font-medium text-text transition hover:bg-surface-0"
      >
        Today
      </button>
      <button
        type="button"
        onclick={() => onShiftPeriod(1)}
        class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
        aria-label="Next period"
      >
        <ChevronRight class="size-4" />
      </button>
    </div>
    <h1 class="ml-1 text-sm font-semibold text-text">{periodTitle}</h1>
  </div>

  <div class="flex items-center gap-2.5">
    {#if viewMode === "agenda"}
      <label class="flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-0 bg-base px-2.5 py-1 text-xs text-subtext-1 hover:border-surface-1">
        <input
          type="checkbox"
          checked={showAgendaNotes}
          onchange={(e) => onToggleAgendaNotes((e.currentTarget as HTMLInputElement).checked)}
          class="size-3 accent-blue"
        />
        <span>Notes</span>
      </label>
    {/if}

    <div class="flex items-center rounded-md border border-surface-1 bg-base p-0.5 text-xs">
      {#each ["week", "month", "agenda"] as mode (mode)}
        <button
          type="button"
          onclick={() => onViewModeChange(mode as CalendarViewMode)}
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
      onclick={onExportIcs}
      disabled={visibleEventCount === 0}
      title={visibleEventCount === 0
        ? "No visible events to export"
        : `Export ${visibleEventCount} visible event${visibleEventCount === 1 ? "" : "s"} as .ics`}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-subtext-1 transition hover:border-surface-2 hover:text-text disabled:cursor-not-allowed disabled:opacity-50"
    >
      <Download class="size-3.5" />
      <span>Export .ics</span>
    </button>

    <button
      type="button"
      onclick={onNewEvent}
      class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110"
    >
      <Plus class="size-3.5" />
      <span>New Event</span>
    </button>
  </div>
</div>
