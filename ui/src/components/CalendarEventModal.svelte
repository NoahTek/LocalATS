<script lang="ts">
  import { Calendar, Trash2, X } from "@lucide/svelte";
  import {
    api,
    type CalendarEventStatus,
    type CalendarEventType,
    type CandidatePoolEntry,
    type Job,
  } from "../lib/api";
  import { ats } from "../lib/state.svelte";

  const modal = $derived(ats.calendarModal);
  const editingEvent = $derived(modal?.event ?? null);

  let title = $state("");
  let eventType = $state<CalendarEventType>("interview");
  let status = $state<CalendarEventStatus>("scheduled");
  let allDay = $state(false);
  let startsLocal = $state("");
  let endsLocal = $state("");
  let location = $state("");
  let notes = $state("");
  let candidateId = $state<string>("");
  let clientId = $state<string>("");
  let jobId = $state<string>("");

  let allJobs = $state<Job[]>([]);
  let candidates = $state<CandidatePoolEntry[]>([]);
  let saving = $state(false);
  let deleting = $state(false);
  let errorMsg = $state<string | null>(null);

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

  function localInputToIso(val: string, isAllDay: boolean): string {
    if (isAllDay) {
      const [y, m, d] = val.split("-").map(Number);
      return new Date(y, (m || 1) - 1, d || 1, 9, 0, 0).toISOString();
    }
    return new Date(val).toISOString();
  }

  $effect(() => {
    const m = ats.calendarModal;
    if (!m) return;

    errorMsg = null;
    void api.listJobs(null).then((jobs) => {
      allJobs = jobs;
    }).catch(() => {
      allJobs = ats.jobs;
    });
    void api.queryTalentPool("", null, 200).then((pool) => {
      candidates = pool;
    }).catch(() => {
      candidates = ats.talentPool;
    });

    if (m.event) {
      const ev = m.event;
      title = ev.title;
      eventType = ev.event_type;
      status = ev.status;
      allDay = ev.all_day;
      startsLocal = ev.all_day
        ? toLocalDateInput(ev.starts_at)
        : toLocalDateTimeInput(ev.starts_at);
      endsLocal = ev.ends_at
        ? ev.all_day
          ? toLocalDateInput(ev.ends_at)
          : toLocalDateTimeInput(ev.ends_at)
        : "";
      location = ev.location ?? "";
      notes = ev.notes ?? "";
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

      eventType = m.defaultEventType ?? "interview";
      status = "scheduled";
      allDay = eventType === "deadline";
      startsLocal = allDay
        ? toLocalDateInput(baseStart.toISOString())
        : toLocalDateTimeInput(baseStart.toISOString());
      endsLocal = allDay ? "" : toLocalDateTimeInput(baseEnd.toISOString());
      title = m.candidateName ? `Interview: ${m.candidateName}` : "";
      location = "";
      notes = "";
      candidateId = m.candidateProfileId != null ? String(m.candidateProfileId) : "";
      clientId = m.clientId != null ? String(m.clientId) : "";
      jobId = m.jobId != null ? String(m.jobId) : "";
    }
  });

  const filteredJobs = $derived.by(() => {
    if (!clientId) return allJobs;
    const cid = Number(clientId);
    return allJobs.filter((j) => j.client_id === cid);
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
      const found = allJobs.find((j) => j.id === Number(nextJobId));
      if (found) clientId = String(found.client_id);
    }
  }

  async function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    if (!title.trim()) {
      errorMsg = "Title is required.";
      return;
    }
    if (!startsLocal) {
      errorMsg = "Start date/time is required.";
      return;
    }

    const startsIso = localInputToIso(startsLocal, allDay);
    const endsIso = endsLocal ? localInputToIso(endsLocal, allDay) : null;
    if (endsIso && new Date(endsIso) < new Date(startsIso)) {
      errorMsg = "End time cannot be before start time.";
      return;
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
        all_day: allDay,
        location: location.trim() || null,
        notes: notes.trim() || null,
        candidate_profile_id: candidateId ? Number(candidateId) : null,
        job_id: jobId ? Number(jobId) : null,
        client_id: clientId ? Number(clientId) : null,
      };

      if (editingEvent) {
        await api.updateCalendarEvent(editingEvent.id, payload);
        ats.showNotice("success", "Calendar event updated.");
      } else {
        await api.createCalendarEvent(payload);
        ats.showNotice("success", "Calendar event scheduled.");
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
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-crust/75 p-4 backdrop-blur-xs"
    role="dialog"
    aria-modal="true"
    aria-label={editingEvent ? "Edit calendar event" : "Schedule calendar event"}
  >
    <div class="w-full max-w-lg rounded-xl border border-surface-1 bg-mantle shadow-2xl">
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

      <form onsubmit={handleSubmit} class="space-y-3.5 p-5">
        {#if errorMsg}
          <div class="rounded-md border border-red/40 bg-red/10 px-3 py-2 text-xs text-red">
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
            <select
              id="cal-type"
              bind:value={eventType}
              class="w-full rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs text-text outline-none focus:border-blue"
            >
              <option value="interview">Interview</option>
              <option value="follow_up">Follow-up</option>
              <option value="deadline">Deadline</option>
              <option value="other">Other</option>
            </select>
          </div>

          <div>
            <label for="cal-status" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
              Status
            </label>
            <select
              id="cal-status"
              bind:value={status}
              class="w-full rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs text-text outline-none focus:border-blue"
            >
              <option value="scheduled">Scheduled</option>
              <option value="completed">Completed</option>
              <option value="cancelled">Cancelled</option>
            </select>
          </div>
        </div>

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
            <input
              id="cal-start"
              type={allDay ? "date" : "datetime-local"}
              bind:value={startsLocal}
              class="w-full rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs text-text outline-none focus:border-blue"
              required
            />
          </div>

          {#if !allDay}
            <div>
              <label for="cal-end" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
                Ends
              </label>
              <input
                id="cal-end"
                type="datetime-local"
                bind:value={endsLocal}
                class="w-full rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs text-text outline-none focus:border-blue"
              />
            </div>
          {/if}
        </div>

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
            <select
              id="cal-candidate"
              bind:value={candidateId}
              class="w-full rounded-md border border-surface-1 bg-base px-2 py-1.5 text-xs text-text outline-none focus:border-blue"
            >
              <option value="">None</option>
              {#each candidates as c (c.id)}
                <option value={String(c.id)}>
                  {`${c.first_name} ${c.last_name}`.trim() || c.email || `#${c.id}`}
                </option>
              {/each}
            </select>
          </div>

          <div>
            <label for="cal-client" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
              Client
            </label>
            <select
              id="cal-client"
              bind:value={clientId}
              class="w-full rounded-md border border-surface-1 bg-base px-2 py-1.5 text-xs text-text outline-none focus:border-blue"
            >
              <option value="">None</option>
              {#each ats.clients as cl (cl.id)}
                <option value={String(cl.id)}>{cl.name}</option>
              {/each}
            </select>
          </div>

          <div>
            <label for="cal-job" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
              Job
            </label>
            <select
              id="cal-job"
              value={jobId}
              onchange={(e) => handleJobChange((e.currentTarget as HTMLSelectElement).value)}
              class="w-full rounded-md border border-surface-1 bg-base px-2 py-1.5 text-xs text-text outline-none focus:border-blue"
            >
              <option value="">None</option>
              {#each filteredJobs as j (j.id)}
                <option value={String(j.id)}>{j.title}</option>
              {/each}
            </select>
          </div>
        </div>

        <div>
          <label for="cal-notes" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Notes
          </label>
          <textarea
            id="cal-notes"
            bind:value={notes}
            rows="3"
            placeholder="Interviewers, prep topics, or follow-up context..."
            class="w-full resize-none rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs text-text outline-none focus:border-blue"
          ></textarea>
        </div>

        <div class="flex items-center justify-between border-t border-surface-0 pt-3">
          {#if editingEvent}
            <button
              type="button"
              disabled={deleting || saving}
              onclick={() => void handleDelete()}
              class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-red/40 bg-red/10 px-3 py-1.5 text-xs font-medium text-red transition hover:bg-red/20 disabled:opacity-50"
            >
              <Trash2 class="size-3.5" />
              <span>{deleting ? "Deleting..." : "Delete"}</span>
            </button>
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
              {saving ? "Saving..." : editingEvent ? "Save Changes" : "Schedule"}
            </button>
          </div>
        </div>
      </form>
    </div>
  </div>
{/if}
