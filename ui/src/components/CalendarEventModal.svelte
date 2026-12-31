<script lang="ts">
  import { Calendar, X } from "@lucide/svelte";
  import {
    api,
    type CalendarEventStatus,
    type CalendarEventType,
    type CandidatePoolEntry,
    type Job,
    type SubmissionDetail,
  } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import Modal from "./Modal.svelte";
  import CalendarEventAssociations from "./calendar/CalendarEventAssociations.svelte";
  import CalendarEventModalFooter from "./calendar/CalendarEventModalFooter.svelte";
  import CalendarEventScheduleSection from "./calendar/CalendarEventScheduleSection.svelte";
  import {
    buildCandidateOptions,
    buildInitialEventFormState,
    computeAllDayToggleRange,
    computeStatusChangeRange,
    filterAvailableClients,
    filterAvailableJobs,
    formatCandidateOptionLabel,
    localInputToIso,
    validateAndBuildEventPayload,
  } from "./calendar/calendarEventForm";

  const modal = $derived(ats.calendarModal);
  const editingEvent = $derived(modal?.event ?? null);

  let title = $state("");
  let eventType = $state<CalendarEventType>("interview");
  let status = $state<CalendarEventStatus>("scheduled");
  let allDay = $state(false);
  let startsLocal = $state("");
  let endsLocal = $state("");
  let location = $state("");
  let description = $state("");
  let candidateId = $state<string>("");
  let clientId = $state<string>("");
  let jobId = $state<string>("");

  let allJobs = $state<Job[]>([]);
  let candidates = $state<CandidatePoolEntry[]>([]);
  let knownCandidateLabels = $state<Record<string, string>>({});
  let candidateSubmissions = $state<SubmissionDetail[]>([]);
  let candidateFetchSeq = 0;
  let lastCandidateSearchQuery = "";
  let candidateSearchTimer: ReturnType<typeof setTimeout> | null = null;
  let saving = $state(false);
  let deleting = $state(false);
  let confirmDelete = $state(false);
  let errorMsg = $state<string | null>(null);

  function fetchCandidates(query: string, isCancelled?: () => boolean) {
    const reqId = ++candidateFetchSeq;
    void api
      .queryTalentPool(query, null, 200)
      .then((pool) => {
        if (isCancelled?.() || reqId !== candidateFetchSeq) return;
        candidates = pool;
        const nextLabels = { ...knownCandidateLabels };
        for (const c of pool) {
          nextLabels[String(c.id)] = formatCandidateOptionLabel(c);
        }
        knownCandidateLabels = nextLabels;
      })
      .catch(() => {
        if (isCancelled?.() || reqId !== candidateFetchSeq) return;
        if (!query.trim()) candidates = ats.talentPool;
      });
  }

  function handleCandidateSearch(query: string) {
    const trimmed = query.trim();
    if (trimmed === lastCandidateSearchQuery) return;
    if (candidateSearchTimer) clearTimeout(candidateSearchTimer);
    candidateSearchTimer = setTimeout(() => {
      if (!ats.calendarModal) return;
      lastCandidateSearchQuery = trimmed;
      fetchCandidates(trimmed);
    }, 180);
  }

  const candidateOptions = $derived(
    buildCandidateOptions(
      candidates,
      knownCandidateLabels,
      candidateId,
      editingEvent?.candidate_name ?? modal?.candidateName
    )
  );

  $effect(() => {
    const m = ats.calendarModal;
    if (!m) return;

    let cancelled = false;
    errorMsg = null;
    confirmDelete = false;
    void api
      .listJobs(null)
      .then((jobs) => {
        if (!cancelled) allJobs = jobs;
      })
      .catch(() => {
        if (!cancelled) allJobs = ats.jobs;
      });
    fetchCandidates("", () => cancelled);
    lastCandidateSearchQuery = "";

    ({
      title,
      eventType,
      status,
      allDay,
      startsLocal,
      endsLocal,
      location,
      description,
      candidateId,
      clientId,
      jobId,
    } = buildInitialEventFormState(m));

    return () => {
      cancelled = true;
      candidateFetchSeq += 1;
      if (candidateSearchTimer) {
        clearTimeout(candidateSearchTimer);
        candidateSearchTimer = null;
      }
    };
  });

  $effect(() => {
    if (!candidateId) {
      candidateSubmissions = [];
      return;
    }
    let cancelled = false;
    void api
      .getCandidateDetails(candidateId)
      .then((details) => {
        if (!cancelled) candidateSubmissions = details?.submissions ?? [];
      })
      .catch(() => {
        if (!cancelled) candidateSubmissions = [];
      });
    return () => {
      cancelled = true;
    };
  });

  const submittedJobIds = $derived(new Set(candidateSubmissions.map((s) => s.job_id)));
  const submittedClientIds = $derived(new Set(candidateSubmissions.map((s) => s.client_id)));

  const hasSubmissions = $derived(candidateSubmissions.length > 0);
  const availableClients = $derived(
    filterAvailableClients(ats.clients, eventType, candidateId, submittedClientIds, hasSubmissions)
  );
  const filteredJobs = $derived(
    filterAvailableJobs(allJobs, eventType, candidateId, clientId, submittedJobIds, hasSubmissions)
  );

  const isStartInPast = $derived.by(() => {
    if (!startsLocal || status !== "scheduled") return false;
    const iso = localInputToIso(startsLocal, allDay);
    return iso ? new Date(iso).getTime() < Date.now() : false;
  });

  function handleAllDayChange(next: boolean) {
    allDay = next;
    ({ startsLocal, endsLocal } = computeAllDayToggleRange(startsLocal, next));
  }

  function handleJobChange(nextJobId: string) {
    jobId = nextJobId;
    if (nextJobId && !clientId) {
      const found = allJobs.find((j) => j.id === nextJobId);
      if (found) clientId = found.client_id;
    }
  }

  function handleStatusChange(next: string) {
    status = next as CalendarEventStatus;
    ({ startsLocal, endsLocal } = computeStatusChangeRange(status, allDay, startsLocal, endsLocal));
  }

  function getFormState() {
    return { title, eventType, status, allDay, startsLocal, endsLocal, location, description, candidateId, clientId, jobId };
  }

  async function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    const result = validateAndBuildEventPayload(getFormState());
    if (!result.ok) {
      errorMsg = result.error;
      return;
    }

    saving = true;
    errorMsg = null;
    try {
      if (editingEvent) {
        await api.updateCalendarEvent(editingEvent.id, result.payload);
        ats.showNotice("success", "Calendar event updated.");
      } else {
        await api.createCalendarEvent(result.payload);
        ats.showNotice(
          "success",
          result.isUnscheduled ? "Event added to unscheduled queue." : "Calendar event scheduled."
        );
      }
      ats.bumpCalendarRefresh();
      ats.closeCalendarEventModal();
    } catch (err) {
      errorMsg = String(err);
    } finally {
      saving = false;
    }
  }

  async function handleDelete() {
    if (!editingEvent) return;
    deleting = true;
    errorMsg = null;
    try {
      await api.deleteCalendarEvent(editingEvent.id);
      ats.closeEventTab(editingEvent.id);
      ats.showNotice("success", "Calendar event deleted.");
      ats.bumpCalendarRefresh();
      ats.closeCalendarEventModal();
    } catch (err) {
      errorMsg = String(err);
    } finally {
      deleting = false;
    }
  }
</script>

{#if modal}
  <Modal
    onClose={() => ats.closeCalendarEventModal()}
    ariaLabelledBy="calendar-event-modal-title"
    class="flex max-h-[90vh] max-w-lg flex-col"
  >
    <div class="flex items-center justify-between border-b border-surface-0 px-5 py-3.5">
      <div class="flex items-center gap-2">
        <Calendar class="size-4 text-blue" />
        <h2 id="calendar-event-modal-title" class="text-sm font-semibold text-text">
          {editingEvent ? "Edit Event" : "Schedule Event"}
        </h2>
      </div>
      <button
        type="button"
        onclick={() => ats.closeCalendarEventModal()}
        class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
        aria-label="Close modal"
      >
        <X class="size-4" />
      </button>
    </div>

    <form onsubmit={handleSubmit} class="max-h-[90vh] flex-1 space-y-3.5 overflow-y-auto p-5">
      {#if errorMsg}
        <div role="alert" class="rounded-md border border-red/40 bg-red/10 px-3 py-2 text-xs text-red">
          {errorMsg}
        </div>
      {/if}

      <div>
        <label for="cal-title" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
          Title *
        </label>
        <input
          id="cal-title"
          type="text"
          bind:value={title}
          placeholder="e.g. Technical Screen — Backend Engineer"
          class="w-full rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs text-text outline-none focus:border-blue"
          required
        />
      </div>

      <CalendarEventScheduleSection
        bind:eventType
        {status}
        {allDay}
        bind:startsLocal
        bind:endsLocal
        {isStartInPast}
        onStatusChange={handleStatusChange}
        onAllDayChange={handleAllDayChange}
      />

      <div>
        <label for="cal-location" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
          Location / Meeting Link
        </label>
        <input
          id="cal-location"
          type="text"
          bind:value={location}
          placeholder="https://meet.google.com/... or Office Room B"
          class="w-full rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs text-text outline-none focus:border-blue"
        />
      </div>

      <CalendarEventAssociations
        {eventType}
        bind:candidateId
        bind:clientId
        {jobId}
        {candidateOptions}
        {availableClients}
        {filteredJobs}
        {submittedClientIds}
        {submittedJobIds}
        onCandidateSearch={handleCandidateSearch}
        onJobChange={handleJobChange}
      />

      <div>
        <label for="cal-description" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
          Description
        </label>
        <textarea
          id="cal-description"
          bind:value={description}
          rows="3"
          placeholder="Agenda, prep topics, or meeting context..."
          class="w-full resize-none rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs text-text outline-none focus:border-blue"
        ></textarea>
      </div>

      <CalendarEventModalFooter
        isEditing={!!editingEvent}
        {status}
        {saving}
        {deleting}
        bind:confirmDelete
        onDelete={() => void handleDelete()}
        onCancel={() => ats.closeCalendarEventModal()}
      />
    </form>
  </Modal>
{/if}
