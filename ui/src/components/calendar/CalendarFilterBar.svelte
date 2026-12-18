<script lang="ts">
  import type { CalendarEventType, Job } from "../../lib/api";
  import { ats } from "../../lib/state.svelte";
  import Select from "../Select.svelte";

  interface Props {
    typeFilter: CalendarEventType | "all";
    clientFilter: string;
    jobFilter: string;
    hideCompleted: boolean;
    filteredJobs: Job[];
    onTypeFilterChange: (value: CalendarEventType | "all") => void;
    onClientFilterChange: (value: string) => void;
    onJobFilterChange: (value: string) => void;
    onToggleHideCompleted: (checked: boolean) => void;
  }

  let {
    typeFilter,
    clientFilter,
    jobFilter,
    hideCompleted,
    filteredJobs,
    onTypeFilterChange,
    onClientFilterChange,
    onJobFilterChange,
    onToggleHideCompleted,
  }: Props = $props();
</script>

<div class="flex flex-wrap items-center gap-2.5 border-b border-surface-0 bg-mantle/60 px-5 py-2 text-xs">
  <Select
    value={typeFilter}
    ariaLabel="Filter by event type"
    class="w-36"
    onchange={(v) => onTypeFilterChange(v as CalendarEventType | "all")}
    options={[
      { value: "all", label: "All Types" },
      { value: "interview", label: "Interviews" },
      { value: "follow_up", label: "Follow-ups" },
      { value: "deadline", label: "Deadlines" },
      { value: "other", label: "Other" },
    ]}
  />

  <Select
    value={clientFilter}
    ariaLabel="Filter by client"
    class="w-44"
    searchable={ats.clients.length > 6}
    onchange={onClientFilterChange}
    options={[
      { value: "all", label: "All Clients" },
      ...ats.clients.map((cl) => ({ value: String(cl.id), label: cl.name })),
    ]}
  />

  <Select
    value={jobFilter}
    ariaLabel="Filter by job"
    class="w-56"
    searchable={filteredJobs.length > 6}
    onchange={onJobFilterChange}
    options={[
      { value: "all", label: "All Jobs" },
      ...filteredJobs.map((j) => {
        const cl =
          clientFilter === "all" ? ats.clients.find((c) => c.id === j.client_id) : null;
        return {
          value: String(j.id),
          label: cl ? `${cl.name} — ${j.title}` : j.title,
        };
      }),
    ]}
  />

  <label class="ml-auto inline-flex cursor-pointer items-center gap-1.5 text-subtext-0">
    <input
      type="checkbox"
      checked={hideCompleted}
      onchange={(e) => onToggleHideCompleted((e.currentTarget as HTMLInputElement).checked)}
      class="size-3.5 accent-blue"
    />
    <span>Hide completed</span>
  </label>
</div>
