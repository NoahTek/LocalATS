<script lang="ts">
  import type { CalendarEventStatus, CalendarEventType } from "../../lib/api";
  import DateTimePicker from "../DateTimePicker.svelte";
  import Select from "../Select.svelte";
  import { EVENT_STATUS_OPTIONS, EVENT_TYPE_OPTIONS } from "./calendarEventForm";

  interface Props {
    eventType: CalendarEventType;
    status: CalendarEventStatus;
    allDay: boolean;
    startsLocal: string;
    endsLocal: string;
    isStartInPast: boolean;
    onStatusChange: (next: string) => void;
    onAllDayChange: (next: boolean) => void;
  }

  let {
    eventType = $bindable(),
    status,
    allDay,
    startsLocal = $bindable(),
    endsLocal = $bindable(),
    isStartInPast,
    onStatusChange,
    onAllDayChange,
  }: Props = $props();
</script>

<div class="grid grid-cols-2 gap-3">
  <div>
    <label for="cal-type" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
      Type
    </label>
    <Select id="cal-type" bind:value={eventType} options={EVENT_TYPE_OPTIONS} />
  </div>

  <div>
    <label for="cal-status" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
      Status
    </label>
    <Select
      id="cal-status"
      value={status}
      onchange={onStatusChange}
      options={EVENT_STATUS_OPTIONS}
    />
  </div>
</div>

{#if status === "unscheduled"}
  <div class="rounded-md border border-dashed border-surface-1 bg-base/60 px-3 py-2 text-[0.6875rem] text-subtext-0">
    No date or time yet — this event will appear in your <span class="font-medium text-text">To be scheduled</span> queue until you drag it onto the calendar or pick a time.
  </div>
{:else}
  <div class="flex items-center gap-2">
    <input
      id="cal-all-day"
      type="checkbox"
      checked={allDay}
      onchange={(e) => onAllDayChange((e.currentTarget as HTMLInputElement).checked)}
      class="size-3.5 accent-blue"
    />
    <label for="cal-all-day" class="cursor-pointer text-xs text-subtext-0">
      All-day event / date-only deadline
    </label>
  </div>

  <div class="grid grid-cols-2 gap-3">
    <div>
      <label for="cal-start" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
        {allDay ? "Date *" : "Starts *"}
      </label>
      <DateTimePicker
        id="cal-start"
        bind:value={startsLocal}
        {allDay}
        placeholder={allDay ? "Select date" : "Select start"}
      />
    </div>

    {#if !allDay}
      <div>
        <label for="cal-end" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
          Ends
        </label>
        <DateTimePicker
          id="cal-end"
          bind:value={endsLocal}
          {allDay}
          allowClear={true}
          align="right"
          placeholder="Optional end time"
        />
      </div>
    {/if}
  </div>

  {#if isStartInPast}
    <div role="status" aria-live="polite" class="text-[0.6875rem] text-yellow">
      This time is in the past — you can still save it to log an earlier event.
    </div>
  {/if}
{/if}
