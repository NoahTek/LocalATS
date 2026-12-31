<script lang="ts">
  import type { CalendarEventType, Client, Job } from "../../lib/api";
  import Select from "../Select.svelte";
  import type { SelectOption } from "./calendarEventForm";

  interface Props {
    eventType: CalendarEventType;
    candidateId: string;
    clientId: string;
    jobId: string;
    candidateOptions: SelectOption[];
    availableClients: Client[];
    filteredJobs: Job[];
    submittedClientIds: Set<string>;
    submittedJobIds: Set<string>;
    onCandidateSearch: (query: string) => void;
    onJobChange: (nextJobId: string) => void;
  }

  let {
    eventType,
    candidateId = $bindable(),
    clientId = $bindable(),
    jobId,
    candidateOptions,
    availableClients,
    filteredJobs,
    submittedClientIds,
    submittedJobIds,
    onCandidateSearch,
    onJobChange,
  }: Props = $props();

  const clientOptions = $derived([
    { value: "", label: "None" },
    ...availableClients.map((cl) => ({
      value: String(cl.id),
      label:
        eventType !== "interview" && submittedClientIds.has(cl.id)
          ? `${cl.name} (Submitted)`
          : cl.name,
    })),
  ]);

  const jobOptions = $derived([
    { value: "", label: "None" },
    ...filteredJobs.map((j) => ({
      value: String(j.id),
      label:
        eventType !== "interview" && submittedJobIds.has(j.id)
          ? `${j.title} (Submitted)`
          : j.title,
    })),
  ]);
</script>

<div class="grid grid-cols-3 gap-2.5">
  <div>
    <label for="cal-candidate" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
      Candidate
    </label>
    <Select
      id="cal-candidate"
      bind:value={candidateId}
      searchable={true}
      onsearch={onCandidateSearch}
      options={candidateOptions}
    />
  </div>

  <div>
    <label for="cal-client" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
      Client
    </label>
    <Select
      id="cal-client"
      bind:value={clientId}
      searchable={availableClients.length > 6}
      options={clientOptions}
    />
  </div>

  <div>
    <label for="cal-job" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
      Job
    </label>
    <Select
      id="cal-job"
      value={jobId}
      searchable={filteredJobs.length > 6}
      onchange={onJobChange}
      options={jobOptions}
    />
  </div>
</div>
