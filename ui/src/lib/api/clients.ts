import { apiFetch, apiJson, isTauri, tauriInvoke } from "./client.ts";
import type { Client, ClientNote, NewClient, UpdateClient } from "./types.ts";

export const clientsApi = {
  listClients: () =>
    isTauri ? tauriInvoke<Client[]>("list_clients") : apiFetch<Client[]>("/api/clients"),

  listArchivedClients: () =>
    isTauri
      ? tauriInvoke<Client[]>("list_archived_clients")
      : apiFetch<Client[]>("/api/clients/archived"),

  createClient: (client: NewClient) =>
    isTauri
      ? tauriInvoke<Client>("create_client", { client })
      : apiJson<Client>("/api/clients", "POST", client),

  updateClient: (clientId: number, client: UpdateClient) =>
    isTauri
      ? tauriInvoke<Client>("update_client", { clientId, client })
      : apiJson<Client>(`/api/clients/${clientId}`, "PUT", client),

  deleteClient: (clientId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_client", { clientId })
      : apiFetch<void>(`/api/clients/${clientId}`, { method: "DELETE" }),

  listClientNotes: (clientId: number) =>
    isTauri
      ? tauriInvoke<ClientNote[]>("list_client_notes", { clientId })
      : apiFetch<ClientNote[]>(`/api/clients/${clientId}/notes`),

  addClientNote: (clientId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<ClientNote>("add_client_note", { clientId, content, pinned })
      : apiJson<ClientNote>(`/api/clients/${clientId}/notes`, "POST", { content, pinned }),

  updateClientNote: (noteId: number, content: string, pinned = false) =>
    isTauri
      ? tauriInvoke<ClientNote>("update_client_note", { noteId, content, pinned })
      : apiJson<ClientNote>(`/api/client-notes/${noteId}`, "PATCH", { content, pinned }),

  deleteClientNote: (noteId: number) =>
    isTauri
      ? tauriInvoke<void>("delete_client_note", { noteId })
      : apiFetch<void>(`/api/client-notes/${noteId}`, { method: "DELETE" }),
};
