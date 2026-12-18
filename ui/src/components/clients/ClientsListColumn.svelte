<script lang="ts">
  import { Building2, ChevronDown, ChevronUp, Plus } from "@lucide/svelte";
  import { api, type Client } from "../../lib/api";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    selectedClient: Client | null;
    onClientContextMenu: (e: MouseEvent, clientId: number) => void;
  }

  let { selectedClient, onClientContextMenu }: Props = $props();

  let showArchived = $state(false);
  let archivedClients = $state<Client[]>([]);
  let loadingArchived = $state(false);

  async function toggleArchived() {
    showArchived = !showArchived;
    if (showArchived) {
      loadingArchived = true;
      try {
        archivedClients = await api.listArchivedClients();
      } catch (err) {
        ats.showNotice("error", `Could not load archived clients: ${String(err)}`);
      } finally {
        loadingArchived = false;
      }
    }
  }

  async function handleUnarchive(client: Client) {
    try {
      await api.updateClient(client.id, {
        name: client.name,
        website: client.website,
        contact_name: client.contact_name,
        contact_email: client.contact_email,
        contact_phone: client.contact_phone,
        fee_percentage: client.fee_percentage,
        notes: client.notes,
        status: "active",
      });
      archivedClients = archivedClients.filter((c) => c.id !== client.id);
      await ats.refreshClients();
    } catch (err) {
      ats.showNotice("error", `Could not unarchive client: ${String(err)}`);
    }
  }

  function toggleCreateClient() {
    ats.openClientModal();
  }
</script>

<!-- Clients Column -->
<section
  class={`flex shrink-0 flex-col overflow-hidden rounded-lg border border-surface-0 bg-mantle ${
    ats.clientsPanelCollapsed
      ? ""
      : "max-h-[45%] @3xl:max-h-none @3xl:w-[310px] @5xl:w-[340px]"
  }`}
>
  <div
    class={`flex items-center justify-between gap-2 bg-base px-4 ${
      ats.clientsPanelCollapsed ? "py-2.5" : "border-b border-surface-0 py-3"
    }`}
  >
    <div class="min-w-0">
      <h2 class="inline-flex max-w-full items-center gap-1.5 text-sm font-bold text-text">
        <Building2 class="size-4 shrink-0 text-blue" />
        <span class="truncate">Clients ({ats.clients.length})</span>
        {#if ats.clientsPanelCollapsed && selectedClient}
          <span class="truncate text-xs font-normal text-subtext-0">• {selectedClient.name}</span>
        {/if}
      </h2>
      {#if !ats.clientsPanelCollapsed}
        <p class="text-[0.6875rem] text-overlay-0">Agency client accounts</p>
      {/if}
    </div>
    <div class="flex shrink-0 items-center gap-1.5">
      {#if !ats.clientsPanelCollapsed}
        <button
          type="button"
          onclick={toggleArchived}
          class={`cursor-pointer rounded-md border px-2 py-1 text-[0.6875rem] font-medium transition ${
            showArchived
              ? "border-yellow/60 bg-yellow/10 text-yellow"
              : "border-surface-1 bg-transparent text-subtext-0 hover:bg-surface-0 hover:text-text"
          }`}
        >
          {showArchived ? "Active" : "Archived"}
        </button>
      {/if}
      <button
        type="button"
        onclick={toggleCreateClient}
        class="inline-flex cursor-pointer items-center gap-1 rounded-md bg-blue px-2.5 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110"
        title="New client"
        aria-label="New client"
      >
        <Plus class="size-3.5" />
        <span>Client</span>
      </button>
      <button
        type="button"
        onclick={() => ats.toggleClientsPanel()}
        class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
        title={ats.clientsPanelCollapsed ? "Expand clients" : "Collapse clients"}
        aria-label={ats.clientsPanelCollapsed ? "Expand clients" : "Collapse clients"}
      >
        {#if ats.clientsPanelCollapsed}
          <ChevronDown class="size-4" />
        {:else}
          <ChevronUp class="size-4" />
        {/if}
      </button>
    </div>
  </div>

  {#if !ats.clientsPanelCollapsed}
    <div class="flex min-h-0 flex-1 flex-col overflow-hidden">
      {#if showArchived}
        <div class="flex-1 space-y-2 overflow-y-auto p-3">
          {#if loadingArchived}
            <p class="p-4 text-center text-xs text-overlay-0">Loading archived clients...</p>
          {:else if archivedClients.length === 0}
            <div class="rounded-lg border border-dashed border-surface-0 p-6 text-center text-xs text-overlay-0">
              No archived clients.
            </div>
          {:else}
            {#each archivedClients as client (client.id)}
              <div class="flex items-center justify-between gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-xs">
                <div class="min-w-0">
                  <div class="truncate font-semibold text-text">{client.name}</div>
                  {#if client.contact_name}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{client.contact_name}</div>
                  {/if}
                </div>
                <button
                  type="button"
                  onclick={() => handleUnarchive(client)}
                  class="shrink-0 cursor-pointer rounded border border-surface-1 px-2 py-1 text-[0.6875rem] font-medium text-subtext-1 hover:border-green hover:text-green"
                >
                  Unarchive
                </button>
              </div>
            {/each}
          {/if}
        </div>
      {/if}

      <div class="flex-1 overflow-y-auto p-2">
        <button
          type="button"
          onclick={() => void ats.selectClient(null)}
          class={`mb-1.5 flex w-full cursor-pointer items-center justify-between rounded-md border px-3 py-2 text-left text-xs transition ${
            ats.selectedClientId === null
              ? "border-blue bg-surface-0 font-semibold text-blue"
              : "border-surface-0 bg-base text-subtext-0 hover:border-surface-1"
          }`}
        >
          <span>All Clients</span>
        </button>

        {#each ats.clients as client (client.id)}
          {@const active = ats.selectedClientId === client.id}
          <button
            type="button"
            onclick={() => void ats.selectClient(client.id)}
            ondblclick={() => void ats.openClientTab(client.id, { focus: true })}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                void ats.selectClient(client.id);
                void ats.openClientTab(client.id, { focus: true });
              }
            }}
            oncontextmenu={(e) => {
              e.preventDefault();
              onClientContextMenu(e, client.id);
            }}
            class={`mb-1.5 flex w-full cursor-pointer flex-col gap-1 rounded-md border p-3 text-left transition ${
              active
                ? "border-blue bg-blue/10"
                : "border-surface-0 bg-base hover:border-surface-1"
            }`}
          >
            <div class="flex items-center justify-between gap-2">
              <span class="min-w-0 truncate text-sm font-semibold text-text">{client.name}</span>
            </div>
            {#if client.contact_name || client.contact_email || client.contact_phone}
              <div class="truncate text-xs text-subtext-0">
                {[client.contact_name, client.contact_email, client.contact_phone]
                  .filter(Boolean)
                  .join(" • ")}
              </div>
            {/if}
            {#if client.notes}
              <p class="line-clamp-2 text-[0.6875rem] text-overlay-0">{client.notes}</p>
            {/if}
          </button>
        {/each}
      </div>
    </div>
  {/if}
</section>
