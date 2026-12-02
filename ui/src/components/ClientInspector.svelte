<script lang="ts">
  import {
    ArrowRight,
    Building2,
    ExternalLink,
    Mail,
    Pencil,
    Phone,
    Trash2,
    UserRound,
    X,
  } from "@lucide/svelte";
  import { formatDate, formatSalary, jobStatusBadgeClass } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";

  let editing = $state(false);
  let saving = $state(false);
  let confirmDelete = $state(false);

  let editName = $state("");
  let editContactName = $state("");
  let editContactEmail = $state("");
  let editContactPhone = $state("");
  let editWebsite = $state("");
  let editFee = $state("");
  let editStatus = $state("active");
  let editNotes = $state("");

  const client = $derived(ats.inspectedClient);
  const clientJobs = $derived(
    client ? (ats.clientJobsCache[client.id] ?? ats.jobs.filter((j) => j.client_id === client.id)) : []
  );
  const notes = $derived(client ? (ats.clientNotesCache[client.id] ?? []) : []);

  $effect(() => {
    void ats.inspectedClientId;
    editing = false;
    confirmDelete = false;
  });

  function startEdit() {
    if (!client) return;
    editName = client.name;
    editContactName = client.contact_name ?? "";
    editContactEmail = client.contact_email ?? "";
    editContactPhone = client.contact_phone ?? "";
    editWebsite = client.website ?? "";
    editFee = client.fee_percentage !== null ? String(client.fee_percentage) : "";
    editStatus = client.status || "active";
    editNotes = client.notes ?? "";
    editing = true;
  }

  async function saveEdit(e: SubmitEvent) {
    e.preventDefault();
    if (!client || !editName.trim()) return;
    saving = true;
    try {
      const feeNum = editFee.trim() ? Number(editFee.trim()) : null;
      await ats.updateClient(client.id, {
        name: editName.trim(),
        contact_name: editContactName.trim() || null,
        contact_email: editContactEmail.trim() || null,
        contact_phone: editContactPhone.trim() || null,
        website: editWebsite.trim() || null,
        fee_percentage: feeNum !== null && Number.isFinite(feeNum) ? feeNum : null,
        status: editStatus,
        notes: editNotes.trim() || null,
      });
      editing = false;
    } finally {
      saving = false;
    }
  }
</script>

{#if !client}
  <div class="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
    <div class="flex h-10 w-10 items-center justify-center rounded-full bg-surface-0 text-blue">
      <Building2 class="size-5" />
    </div>
    <h2 class="text-sm font-semibold text-text">No Client Selected</h2>
    <p class="text-xs leading-relaxed text-overlay-0">
      Click any client in Clients & Jobs to inspect their account details, fee terms, requisitions, and notes.
    </p>
  </div>
{:else}
  <!-- Client Header -->
  <div class="border-b border-surface-0 bg-base p-4">
    <div class="flex items-start justify-between gap-2">
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-1.5">
          <h2 class="truncate text-base font-bold text-rosewater">{client.name}</h2>
          <span
            class={`rounded px-1.5 py-0.5 text-[10px] font-semibold uppercase ${
              client.status === "archived"
                ? "bg-yellow/15 text-yellow"
                : "bg-green/15 text-green"
            }`}
          >
            {client.status}
          </span>
        </div>
        {#if client.fee_percentage !== null}
          <p class="mt-0.5 text-xs font-medium text-green">{client.fee_percentage}% placement fee</p>
        {/if}
      </div>

      <div class="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          onclick={() => (editing ? (editing = false) : startEdit())}
          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-surface-1 bg-mantle px-2 py-1 text-[11px] font-medium text-subtext-1 hover:border-blue hover:text-blue"
        >
          {#if editing}
            <X class="size-3" />
            <span>Cancel</span>
          {:else}
            <Pencil class="size-3" />
            <span>Edit</span>
          {/if}
        </button>

        {#if confirmDelete}
          <button
            type="button"
            onclick={() => void ats.deleteClient(client.id)}
            class="cursor-pointer rounded-md bg-red px-2 py-1 text-[11px] font-bold text-on-accent hover:brightness-110"
          >
            Confirm?
          </button>
        {:else}
          <button
            type="button"
            onclick={() => (confirmDelete = true)}
            class="cursor-pointer rounded-md border border-surface-1 bg-mantle p-1.5 text-red hover:border-red/60 hover:bg-red/10"
            title="Delete client"
            aria-label="Delete client"
          >
            <Trash2 class="size-3.5" />
          </button>
        {/if}
      </div>
    </div>
  </div>

  <!-- Client Body -->
  <div class="flex-1 overflow-y-auto p-4">
    <div class="flex flex-col gap-4">
      {#if editing}
        <form
          onsubmit={saveEdit}
          class="flex flex-col gap-2 rounded-lg border border-blue/40 bg-base p-3 text-xs"
        >
          <div class="text-[11px] font-semibold tracking-wider text-blue uppercase">
            Edit Client Account
          </div>
          <input
            required
            bind:value={editName}
            placeholder="Client company name *"
            class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
          />
          <div class="grid grid-cols-2 gap-2">
            <input
              bind:value={editContactName}
              placeholder="Contact name"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <input
              type="number"
              step="0.5"
              bind:value={editFee}
              placeholder="Fee %"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <input
              bind:value={editContactEmail}
              placeholder="Contact email"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <input
              bind:value={editContactPhone}
              placeholder="Phone"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <input
              bind:value={editWebsite}
              placeholder="Website URL"
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            />
            <select
              aria-label="Client status"
              bind:value={editStatus}
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            >
              <option value="active">active</option>
              <option value="archived">archived</option>
            </select>
          </div>
          <textarea
            rows="2"
            bind:value={editNotes}
            placeholder="Account summary..."
            class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
          ></textarea>
          <div class="flex justify-end gap-2">
            <button
              type="button"
              onclick={() => (editing = false)}
              class="cursor-pointer rounded bg-surface-0 px-2.5 py-1 text-[11px] font-medium text-text hover:bg-surface-1"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving || !editName.trim()}
              class="cursor-pointer rounded bg-green px-3 py-1 text-[11px] font-bold text-on-accent hover:brightness-110 disabled:opacity-50"
            >
              {saving ? "Saving..." : "Save Client"}
            </button>
          </div>
        </form>
      {:else}
        <!-- Contact & Account Info -->
        <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
          <div class="mb-2 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
            Contact & Account
          </div>
          <dl class="space-y-1.5">
            <div class="flex items-center justify-between gap-2">
              <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                <UserRound class="size-3" />
                <span>Contact</span>
              </dt>
              <dd class="truncate text-subtext-1">{client.contact_name ?? "—"}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                <Mail class="size-3" />
                <span>Email</span>
              </dt>
              <dd class="select-all truncate text-subtext-1">{client.contact_email ?? "—"}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                <Phone class="size-3" />
                <span>Phone</span>
              </dt>
              <dd class="select-all truncate text-subtext-1">{client.contact_phone ?? "—"}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                <ExternalLink class="size-3" />
                <span>Website</span>
              </dt>
              <dd class="truncate text-blue">{client.website ?? "—"}</dd>
            </div>
            <div class="flex items-center justify-between gap-2">
              <dt class="text-overlay-0">Created</dt>
              <dd class="text-subtext-0">{formatDate(client.created_at)}</dd>
            </div>
          </dl>
        </div>
      {/if}

      {#if client.notes}
        <div class="rounded-lg border border-surface-0 bg-base p-3">
          <div class="mb-1 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
            Account Summary
          </div>
          <p class="whitespace-pre-wrap text-xs leading-relaxed text-subtext-1">{client.notes}</p>
        </div>
      {/if}

      <!-- Client Requisitions -->
      <div>
        <div class="mb-1.5 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
          Requisitions ({clientJobs.length})
        </div>
        {#if clientJobs.length === 0}
          <p class="text-xs text-overlay-0">No requisitions created for this client yet.</p>
        {:else}
          <div class="space-y-1.5">
            {#each clientJobs as job (job.id)}
              <div class="flex items-center justify-between gap-2 rounded-md border border-surface-0 bg-base p-2.5 text-xs">
                <button
                  type="button"
                  onclick={() => void ats.openJobTab(job.id, { focus: true })}
                  class="min-w-0 flex-1 cursor-pointer text-left"
                >
                  <div class="flex items-center gap-1.5">
                    <span class="truncate font-semibold text-rosewater hover:underline">
                      {job.title}
                    </span>
                    <span
                      class={`rounded px-1.5 py-0.5 text-[9px] font-semibold uppercase ${jobStatusBadgeClass(
                        job.status
                      )}`}
                    >
                      {job.status}
                    </span>
                  </div>
                  <div class="truncate text-[11px] text-overlay-0">
                    {job.location ?? "Remote"} • {formatSalary(job.salary_min, job.salary_max, job.currency)}
                  </div>
                </button>
                <button
                  type="button"
                  onclick={() => void ats.jumpToBoard(job.client_id, job.id)}
                  class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded bg-surface-0 px-2 py-1 text-[11px] font-semibold text-green hover:bg-surface-1"
                >
                  <span>Board</span>
                  <ArrowRight class="size-3" />
                </button>
              </div>
            {/each}
          </div>
        {/if}
      </div>

      <!-- Timestamped Client Notes -->
      <NotesLog
        title="Client Notes"
        placeholder="Add call log, contract terms, stakeholder notes..."
        entityKey={client.id}
        {notes}
        onAdd={(content) => ats.addClientNote(client.id, content)}
        onUpdate={(noteId, content) => ats.updateClientNote(client.id, noteId, content)}
        onDelete={(noteId) => ats.deleteClientNote(client.id, noteId)}
      />
    </div>
  </div>
{/if}
