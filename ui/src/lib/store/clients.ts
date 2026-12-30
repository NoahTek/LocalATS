import { api, type NewClient, type UpdateClient } from "../api";
import { formatError } from "../format";
import { omitKey } from "../store-types";
import { isCurrentRequest, nextRequestId, type AtsStoreContext } from "./context";

export async function refreshClients(ctx: AtsStoreContext, autoSelectFirst = false) {
  const reqId = nextRequestId(ctx, "clients");
  const clients = await api.listClients();
  if (!isCurrentRequest(ctx, "clients", reqId)) return;
  ctx.clients = clients;
  if (ctx.selectedClientId !== null && !clients.some((c) => c.id === ctx.selectedClientId)) {
    ctx.selectedClientId = clients[0]?.id ?? null;
    ctx.selectedJobId = null;
  } else if (autoSelectFirst && ctx.selectedClientId === null && clients.length > 0) {
    ctx.selectedClientId = clients[0].id;
  }
  await ctx.refreshJobs();
}

export async function selectClient(ctx: AtsStoreContext, clientId: string | null) {
  ctx.selectedClientId = clientId;
  ctx.selectedJobId = null;
  try {
    await ctx.refreshJobs();
  } catch (e) {
    ctx.showNotice("error", `Failed to load jobs for client: ${formatError(e)}`);
  }
}

export async function archiveClient(ctx: AtsStoreContext, clientId: string) {
  const client = ctx.clients.find((c) => c.id === clientId);
  if (!client) return;
  await ctx.runAction(
    "Failed to archive client",
    async () => {
      await api.updateClient(clientId, {
        name: client.name,
        website: client.website,
        contact_name: client.contact_name,
        contact_email: client.contact_email,
        contact_phone: client.contact_phone,
        fee_percentage: client.fee_percentage,
        notes: client.notes,
        status: "archived",
      });
      ctx.closeClientTab(clientId);
      ctx.clientJobsCache = omitKey(ctx.clientJobsCache, clientId);
      await ctx.refreshClients();
    },
    { successMessage: `Archived ${client.name}.` }
  );
}

export async function createClient(ctx: AtsStoreContext, payload: NewClient) {
  return ctx.runAction(
    "Failed to create client",
    async () => {
      const client = await api.createClient(payload);
      await ctx.refreshClients();
      await ctx.selectClient(client.id);
      await ctx.openClientTab(client.id, { focus: true });
      return client;
    },
    { successMessage: (c) => `Client "${c.name}" created.`, rethrow: true }
  );
}

export async function updateClient(
  ctx: AtsStoreContext,
  clientId: string,
  payload: UpdateClient
) {
  return ctx.runAction(
    "Failed to update client",
    async () => {
      const client = await api.updateClient(clientId, payload);
      await ctx.refreshClients();
      if (ctx.selectedCandidateId !== null) {
        await ctx.refreshCachedCandidate(ctx.selectedCandidateId);
      }
      return client;
    },
    { successMessage: (c) => `Client "${c.name}" updated.`, rethrow: true }
  );
}

export async function deleteClient(ctx: AtsStoreContext, clientId: string) {
  const targetName = ctx.clients.find((c) => c.id === clientId)?.name;
  await ctx.runAction(
    "Failed to delete client",
    async () => {
      const jobsToClose = ctx.openJobIds.filter(
        (jid) => ctx.allJobsCache[jid]?.client_id === clientId
      );
      await api.deleteClient(clientId);
      ctx.closeClientTab(clientId);
      for (const jid of jobsToClose) ctx.closeJobTab(jid);
      await Promise.all([ctx.refreshClients(), ctx.refreshTalentPool()]);
      if (ctx.selectedCandidateId !== null) {
        await ctx.refreshCachedCandidate(ctx.selectedCandidateId);
      }
    },
    { successMessage: targetName ? `Client "${targetName}" deleted.` : "Client deleted." }
  );
}

async function refreshOpenClientNotes(ctx: AtsStoreContext, clientId: string) {
  if (!ctx.openClientIds.includes(clientId)) return;
  const reqId = nextRequestId(ctx, `client-notes:${clientId}`);
  const notes = await api.listClientNotes(clientId);
  if (
    !isCurrentRequest(ctx, `client-notes:${clientId}`, reqId) ||
    !ctx.openClientIds.includes(clientId)
  ) {
    return;
  }
  ctx.clientNotesCache = { ...ctx.clientNotesCache, [clientId]: notes };
}

export async function addClientNote(
  ctx: AtsStoreContext,
  clientId: string,
  content: string,
  pinned = false
) {
  await ctx.runAction(
    "Failed to save client note",
    async () => {
      await api.addClientNote(clientId, content, pinned);
      await refreshOpenClientNotes(ctx, clientId);
    },
    { successMessage: "Client note saved." }
  );
}

export async function updateClientNote(
  ctx: AtsStoreContext,
  clientId: string,
  noteId: string,
  content: string,
  pinned = false
) {
  await ctx.runAction(
    "Failed to update client note",
    async () => {
      await api.updateClientNote(noteId, content, pinned);
      await refreshOpenClientNotes(ctx, clientId);
    },
    { successMessage: "Client note updated." }
  );
}

export async function deleteClientNote(
  ctx: AtsStoreContext,
  clientId: string,
  noteId: string
) {
  await ctx.runAction(
    "Failed to delete client note",
    async () => {
      await api.deleteClientNote(noteId);
      await refreshOpenClientNotes(ctx, clientId);
    },
    { successMessage: "Client note deleted." }
  );
}
