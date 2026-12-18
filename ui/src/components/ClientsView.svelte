<script lang="ts">
  import { ats } from "../lib/state.svelte";
  import ClientJobsColumn from "./clients/ClientJobsColumn.svelte";
  import ClientsListColumn from "./clients/ClientsListColumn.svelte";
  import ContextMenu from "./ContextMenu.svelte";

  let contextMenu = $state<{
    x: number;
    y: number;
    kind: "client" | "job";
    id: number;
  } | null>(null);

  const selectedClient = $derived(
    ats.clients.find((c) => c.id === ats.selectedClientId) ?? null
  );
</script>

<div class="@container flex h-full flex-1 overflow-hidden">
  <div
    class={`flex h-full w-full flex-col gap-4 overflow-hidden p-5 ${
      ats.clientsPanelCollapsed ? "" : "@3xl:flex-row"
    }`}
  >
    <ClientsListColumn
      {selectedClient}
      onClientContextMenu={(e, id) => {
        contextMenu = { x: e.clientX, y: e.clientY, kind: "client", id };
      }}
    />

    <ClientJobsColumn
      {selectedClient}
      onJobContextMenu={(e, id) => {
        contextMenu = { x: e.clientX, y: e.clientY, kind: "job", id };
      }}
    />
  </div>
</div>

{#if contextMenu}
  {@const menu = contextMenu}
  {@const targetJob = menu.kind === "job" ? ats.jobs.find((j) => j.id === menu.id) : undefined}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    items={menu.kind === "client"
      ? [
          {
            label: "Edit Client",
            icon: "edit",
            onClick: () => {
              const targetClient = ats.clients.find((c) => c.id === menu.id);
              if (targetClient) ats.openClientModal(targetClient);
            },
          },
          {
            label: "Add Note",
            icon: "note",
            onClick: () => {
              void ats.openClientTab(menu.id, { focus: true, expand: true, focusNote: true });
            },
          },
          {
            label: "Archive Client",
            icon: "archive",
            onClick: () => {
              void ats.archiveClient(menu.id);
            },
          },
          {
            label: "Delete Client",
            icon: "delete",
            danger: true,
            onClick: () => {
              void ats.deleteClient(menu.id);
            },
          },
        ]
      : [
          {
            label: "Edit Job",
            icon: "edit",
            onClick: () => {
              if (targetJob) ats.openJobModal({ job: targetJob });
            },
          },
          {
            label: "Edit Pipeline",
            icon: "pipeline",
            onClick: () => {
              if (targetJob) {
                ats.pendingEditPipelineJobId = targetJob.id;
                void ats.jumpToBoard(targetJob.client_id, targetJob.id);
              }
            },
          },
          {
            label: "Add Note",
            icon: "note",
            onClick: () => {
              void ats.openJobTab(menu.id, { focus: true, expand: true, focusNote: true });
            },
          },
          {
            label: "Archive Job",
            icon: "archive",
            onClick: () => {
              void ats.archiveJob(menu.id);
            },
          },
          {
            label: "Delete Job",
            icon: "delete",
            danger: true,
            onClick: () => {
              void ats.deleteJob(menu.id);
            },
          },
        ]}
    onClose={() => (contextMenu = null)}
  />
{/if}
