<script lang="ts">
  import { Calendar, Trash2, X } from "@lucide/svelte";
  import {
    api,
    type CalendarEventStatus,
    type CalendarEventType,
    type CandidatePoolEntry,
    type Job,
    type SubmissionDetail,
  } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import DateTimePicker from "./DateTimePicker.svelte";
  import Modal from "./Modal.svelte";
  import Select from "./Select.svelte";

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

  function formatCandidateOptionLabel(c: CandidatePoolEntry): string {
    return `${c.first_name} ${c.last_name}`.trim() || c.email || `#${c.id}`;
  }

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
        if (!query.trim()) {
          candidates = ats.talentPool;
        }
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

  const candidateOptions = $derived.by(() => {
    const opts = candidates.map((c) => ({
      value: String(c.id),
      label: formatCandidateOptionLabel(c),
    }));
    if (candidateId && !opts.some((o) => o.value === candidateId)) {
      const label =
        knownCandidateLabels[candidateId] ??
        editingEvent?.candidate_name ??
        modal?.candidateName ??
        `#${candidateId}`;
      opts.unshift({ value: candidateId, label });
    }
    return [{ value: "", label: "None" }, ...opts];
  });

  function toLocalDateTimeInput(iso: string): string {
    const d = new Date(iso);
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  function toLocalDateInput(iso: string): string {
    const d = new Date(iso);
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  }

  function localInputToIso(val: string, isAllDay: boolean): string | null {
    const d = isAllDay
      ? (() => {
          const [y, m, day] = val.split("-").map(Number);
          return new Date(y, (m || 1) - 1, day || 1, 12, 0, 0);
        })()
      : new Date(val);
    return Number.isFinite(d.getTime()) ? d.toISOString() : null;
  }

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

    if (m.event) {
      const ev = m.event;
      title = ev.title;
      eventType = ev.event_type;
      if (!ev.starts_at && m.defaultStartsAt) {
        const baseStart = new Date(m.defaultStartsAt);
        const baseEnd = new Date(baseStart.getTime() + 45 * 60 * 1000);
        const nextAllDay = ev.all_day || ev.event_type === "deadline";
        status = "scheduled";
        allDay = nextAllDay;
        startsLocal = nextAllDay
          ? toLocalDateInput(baseStart.toISOString())
          : toLocalDateTimeInput(baseStart.toISOString());
        endsLocal = nextAllDay ? "" : toLocalDateTimeInput(baseEnd.toISOString());
      } else {
        status = ev.status;
        allDay = ev.all_day;
        startsLocal = ev.starts_at
          ? ev.all_day
            ? toLocalDateInput(ev.starts_at)
            : toLocalDateTimeInput(ev.starts_at)
          : "";
        endsLocal = ev.ends_at
          ? ev.all_day
            ? toLocalDateInput(ev.ends_at)
            : toLocalDateTimeInput(ev.ends_at)
          : "";
      }
      location = ev.location ?? "";
      description = ev.description ?? "";
      candidateId = ev.candidate_profile_id != null ? String(ev.candidate_profile_id) : "";
      clientId = ev.client_id != null ? String(ev.client_id) : "";
      jobId = ev.job_id != null ? String(ev.job_id) : "";
    } else {
      const baseStart = m.defaultStartsAt
        ? new Date(m.defaultStartsAt)
        : (() => {
            const d = new Date();
            d.setMinutes(0, 0, 0);
            d.setHours(d.getHours() + 1);
            return d;
          })();
      const baseEnd = new Date(baseStart.getTime() + 45 * 60 * 1000);

      const nextEventType = m.defaultEventType ?? "interview";
      const nextAllDay = nextEventType === "deadline";
      eventType = nextEventType;
      status = "scheduled";
      allDay = nextAllDay;
      startsLocal = nextAllDay
        ? toLocalDateInput(baseStart.toISOString())
        : toLocalDateTimeInput(baseStart.toISOString());
      endsLocal = nextAllDay ? "" : toLocalDateTimeInput(baseEnd.toISOString());
      title = m.candidateName ? `Interview: ${m.candidateName}` : "";
      location = "";
      description = "";
      candidateId = m.candidateProfileId != null ? String(m.candidateProfileId) : "";
      clientId = m.clientId != null ? String(m.clientId) : "";
      jobId = m.jobId != null ? String(m.jobId) : "";
    }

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
        if (!cancelled) {
          candidateSubmissions = details?.submissions ?? [];
        }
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

  const availableClients = $derived.by(() => {
    if (eventType === "interview" && candidateId && candidateSubmissions.length > 0) {
      return ats.clients.filter((c) => submittedClientIds.has(c.id));
    }
    return ats.clients;
  });

  const filteredJobs = $derived.by(() => {
    let list = allJobs;
    if (eventType === "interview" && candidateId && candidateSubmissions.length > 0) {
      list = list.filter((j) => submittedJobIds.has(j.id));
    }
    if (clientId) {
      list = list.filter((j) => j.client_id === clientId);
    }
    return list;
  });

  const isStartInPast = $derived.by(() => {
    if (!startsLocal || status !== "scheduled") return false;
    const iso = localInputToIso(startsLocal, allDay);
    if (!iso) return false;
    return new Date(iso).getTime() < Date.now();
  });

  function handleAllDayChange(next: boolean) {
    allDay = next;
    if (next) {
      startsLocal = startsLocal ? startsLocal.slice(0, 10) : toLocalDateInput(new Date().toISOString());
      endsLocal = "";
    } else {
      const datePart = startsLocal ? startsLocal.slice(0, 10) : toLocalDateInput(new Date().toISOString());
      startsLocal = `${datePart}T10:00`;
      endsLocal = `${datePart}T10:45`;
    }
  }

  function handleJobChange(nextJobId: string) {
    jobId = nextJobId;
    if (nextJobId && !clientId) {
      const found = allJobs.find((j) => j.id === nextJobId);
      if (found) clientId = found.client_id;
    }
  }

  function handleStatusChange(next: string) {
    const nextStatus = next as CalendarEventStatus;
    status = nextStatus;
    if (nextStatus !== "unscheduled" && !startsLocal) {
      const d = new Date();
      d.setMinutes(0, 0, 0);
      d.setHours(d.getHours() + 1);
      const end = new Date(d.getTime() + 45 * 60 * 1000);
      startsLocal = allDay ? toLocalDateInput(d.toISOString()) : toLocalDateTimeInput(d.toISOString());
      endsLocal = allDay ? "" : toLocalDateTimeInput(end.toISOString());
    }
  }

  async function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    if (!title.trim()) {
      errorMsg = "Title is required.";
      return;
    }

    const isUnscheduled = status === "unscheduled";
    let startsIso: string | null = null;
    let endsIso: string | null = null;

    if (!isUnscheduled) {
      if (!startsLocal) {
        errorMsg = "Start date/time is required.";
        return;
      }
      startsIso = localInputToIso(startsLocal, allDay);
      if (!startsIso) {
        errorMsg = "Start date/time is invalid.";
        return;
      }
      endsIso = endsLocal ? localInputToIso(endsLocal, allDay) : null;
      if (endsLocal && !endsIso) {
        errorMsg = "End date/time is invalid.";
        return;
      }
      if (endsIso && new Date(endsIso) < new Date(startsIso)) {
        errorMsg = "End time cannot be before start time.";
        return;
      }
    }

    saving = true;
    errorMsg = null;
    try {
      const payload = {
        title: title.trim(),
        event_type: eventType,
        status,
        starts_at: startsIso,
        ends_at: endsIso,
        all_day: isUnscheduled ? false : allDay,
        location: location.trim() || null,
        description: description.trim() || null,
        candidate_profile_id: candidateId || null,
        job_id: jobId || null,
        client_id: clientId || null,
      };

      if (editingEvent) {
        await api.updateCalendarEvent(editingEvent.id, payload);
        ats.showNotice("success", "Calendar event updated.");
      } else {
        await api.createCalendarEvent(payload);
        ats.showNotice(
          "success",
          isUnscheduled ? "Event added to unscheduled queue." : "Calendar event scheduled."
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
    ariaLabel={editingEvent ? "Edit calendar event" : "Schedule calendar event"}
    class="flex max-h-[90vh] max-w-lg flex-col"
  >
      <div class="flex items-center justify-between border-b border-surface-0 px-5 py-3.5">
        <div class="flex items-center gap-2">
          <Calendar class="size-4 text-blue" />
          <h2 class="text-sm font-semibold text-text">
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

        <div class="grid grid-cols-2 gap-3">
          <div>
            <label for="cal-type" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
              Type
            </label>
            <Select
              id="cal-type"
              bind:value={eventType}
              options={[
                { value: "interview", label: "Interview" },
                { value: "follow_up", label: "Follow-up" },
                { value: "deadline", label: "Deadline" },
                { value: "other", label: "Other" },
              ]}
            />
          </div>

          <div>
            <label for="cal-status" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
              Status
            </label>
            <Select
              id="cal-status"
              value={status}
              onchange={handleStatusChange}
              options={[
                { value: "unscheduled", label: "To be scheduled" },
                { value: "scheduled", label: "Scheduled" },
                { value: "completed", label: "Completed" },
                { value: "cancelled", label: "Cancelled" },
              ]}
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
              onchange={(e) => handleAllDayChange((e.currentTarget as HTMLInputElement).checked)}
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

        <div class="grid grid-cols-3 gap-2.5">
          <div>
            <label for="cal-candidate" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
              Candidate
            </label>
            <Select
              id="cal-candidate"
              bind:value={candidateId}
              searchable={true}
              onsearch={handleCandidateSearch}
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
              options={[
                { value: "", label: "None" },
                ...availableClients.map((cl) => ({
                  value: String(cl.id),
                  label:
                    eventType !== "interview" && submittedClientIds.has(cl.id)
                      ? `${cl.name} (Submitted)`
                      : cl.name,
                })),
              ]}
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
              onchange={handleJobChange}
              options={[
                { value: "", label: "None" },
                ...filteredJobs.map((j) => ({
                  value: String(j.id),
                  label:
                    eventType !== "interview" && submittedJobIds.has(j.id)
                      ? `${j.title} (Submitted)`
                      : j.title,
                })),
              ]}
            />
          </div>
        </div>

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

        <div class="flex items-center justify-between border-t border-surface-0 pt-3">
          {#if editingEvent}
            {#if confirmDelete}
              <div class="inline-flex items-center gap-1.5">
                <span class="sr-only" role="status" aria-live="polite">
                  Confirm deletion of this event
                </span>
                <button
                  type="button"
                  disabled={deleting || saving}
                  onclick={() => void handleDelete()}
                  class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-red px-3 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110 disabled:opacity-50"
                >
                  <Trash2 class="size-3.5" />
                  <span>{deleting ? "Deleting..." : "Confirm?"}</span>
                </button>
                <button
                  type="button"
                  disabled={deleting}
                  onclick={() => (confirmDelete = false)}
                  class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1.5 text-xs font-medium text-subtext-0 transition hover:text-text disabled:opacity-50"
                >
                  Cancel
                </button>
              </div>
            {:else}
              <button
                type="button"
                disabled={deleting || saving}
                onclick={() => (confirmDelete = true)}
                class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-red/40 bg-red/10 px-3 py-1.5 text-xs font-medium text-red transition hover:bg-red/20 disabled:opacity-50"
                title="Delete event"
                aria-label="Delete event"
              >
                <Trash2 class="size-3.5" />
                <span>Delete</span>
              </button>
            {/if}
          {:else}
            <span></span>
          {/if}

          <div class="flex items-center gap-2">
            <button
              type="button"
              onclick={() => ats.closeCalendarEventModal()}
              class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs font-medium text-subtext-0 transition hover:text-text"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving || deleting}
              class="cursor-pointer rounded-md bg-blue px-4 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
            >
              {saving ? "Saving..." : editingEvent ? "Save Changes" : status === "unscheduled" ? "Add to Queue" : "Schedule"}
            </button>
          </div>
        </div>
      </form>
  </Modal>
{/if}
