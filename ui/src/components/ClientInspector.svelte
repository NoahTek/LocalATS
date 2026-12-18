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
  } from "@lucide/svelte";
  import { formatDate, formatSalary, jobStatusBadgeClass } from "../lib/format";
  import { ats } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";

  let confirmDelete = $state(false);

  const client = $derived(ats.inspectedClient);
  const clientJobs = $derived(
    client ? (ats.clientJobsCache[client.id] ?? ats.jobs.filter((j) => j.client_id === client.id)) : []
  );
  const notes = $derived(client ? (ats.clientNotesCache[client.id] ?? []) : []);

  $effect(() => {
    void ats.inspectedClientId;
    confirmDelete = false;
  });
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
    <div class="min-w-0">
      <div class="flex flex-wrap items-center gap-1.5">
        <h2 class="truncate text-base font-bold text-rosewater">{client.name}</h2>
        <span
          class={`rounded px-1.5 py-0.5 text-[0.625rem] font-semibold uppercase ${
            client.status === "archived"
              ? "bg-yellow/15 text-yellow"
              : "bg-green/15 text-green"
          }`}
        >
          {client.status}
        </span>
      </div>
    </div>
  </div>

  <!-- Client Body -->
  <div class="flex-1 overflow-y-auto p-4">
    <div class="flex flex-col gap-4">
        <!-- Contact & Account Info -->
        <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
          <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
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

      {#if client.notes}
        <div class="rounded-lg border border-surface-0 bg-base p-3">
          <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Account Summary
          </div>
          <p class="whitespace-pre-wrap [overflow-wrap:anywhere] text-xs leading-relaxed text-subtext-1">{client.notes}</p>
        </div>
      {/if}

      <!-- Client Requisitions -->
      <div>
        <div class="mb-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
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
                      class={`rounded px-1.5 py-0.5 text-[0.5625rem] font-semibold uppercase ${jobStatusBadgeClass(
                        job.status
                      )}`}
                    >
                      {job.status}
                    </span>
                  </div>
                  <div class="truncate text-[0.6875rem] text-overlay-0">
                    {job.location ?? "Remote"} • {formatSalary(job.salary_min, job.salary_max, job.currency)}
                  </div>
                </button>
                <button
                  type="button"
                  onclick={() => void ats.jumpToBoard(job.client_id, job.id)}
                  class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded bg-surface-0 px-2 py-1 text-[0.6875rem] font-semibold text-green hover:bg-surface-1"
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
        enablePinning={true}
        onAdd={(content, _appId, pinned) => ats.addClientNote(client.id, content, pinned)}
        onUpdate={(noteId, content, _appId, pinned) => ats.updateClientNote(client.id, noteId, content, pinned)}
        onDelete={(noteId) => ats.deleteClientNote(client.id, noteId)}
      />
    </div>
  </div>

  <!-- Client Footer Actions -->
  <div class="@container border-t border-surface-0 bg-base p-3">
    <div class="grid grid-cols-2 gap-2 @[460px]:flex @[460px]:items-center @[460px]:justify-between">
      <button
        type="button"
        onclick={() => ats.openClientModal(client)}
        class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue @[460px]:order-2 @[460px]:px-3"
      >
        <Pencil class="size-3.5" />
        <span>Edit</span>
      </button>

      {#if confirmDelete}
        <button
          type="button"
          onclick={() => void ats.deleteClient(client.id)}
          class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md bg-red px-2.5 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110 @[460px]:order-1 @[460px]:px-3"
        >
          <Trash2 class="size-3.5" />
          <span>Confirm?</span>
        </button>
      {:else}
        <button
          type="button"
          onclick={() => (confirmDelete = true)}
          class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border border-red/30 bg-red/10 px-2.5 py-1.5 text-xs font-medium text-red transition hover:bg-red/20 @[460px]:order-1 @[460px]:px-3"
          title="Delete client"
          aria-label="Delete client"
        >
          <Trash2 class="size-3.5" />
          <span>Delete</span>
        </button>
      {/if}
    </div>
  </div>
{/if}
