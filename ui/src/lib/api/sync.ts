import { apiFetch, isTauri, tauriInvoke } from "./client.ts";

export type DefaultStorageMode = "local_only" | "both" | "server_only";

export interface SyncConfig {
  enabled: boolean;
  server_url: string;
  auth_token: string | null;
  device_id: string;
  sync_interval_secs: number;
  default_storage_mode: DefaultStorageMode;
  last_sync_seq: number;
  last_synced_at: string | null;
}

export type SyncConnectionState = "offline" | "connected_syncing" | "synced" | "error";

export interface SyncRuntimeStatus {
  state: SyncConnectionState;
  last_synced_at: string | null;
  last_error: string | null;
  pending_changes: number;
  pending_uploads: number;
  server_seq: number;
}

/** Response from `GET /api/sync/status` and `test_server_connection`. */
export interface SyncStatusInfo {
  server_seq: number;
  pending_local_changes: number;
}

export type FileKind = "resume" | "job_attachment";

export type StorageLocation = "local" | "server" | "both" | "pending";

export interface StorageItem {
  id: string;
  kind: FileKind;
  file_name: string;
  file_size: number;
  mime_type: string | null;
  sha256: string | null;
  has_local: boolean;
  has_remote: boolean;
  pending_upload: boolean;
  remote_verified_at: string | null;
  location: StorageLocation;
  parent_id: string;
  parent_label: string;
  uploaded_at: string;
}

export interface StorageSummary {
  local_bytes: number;
  server_bytes: number;
  local_only_count: number;
  server_only_count: number;
  both_count: number;
  pending_count: number;
  total_count: number;
}

export interface BulkFileRef {
  kind: FileKind;
  id: string;
}

export interface BulkSkip {
  kind: FileKind;
  id: string;
  reason: string;
}

export interface BulkError {
  kind: FileKind;
  id: string;
  error: string;
}

export interface BulkFileResult {
  succeeded: string[];
  skipped: BulkSkip[];
  failed: BulkError[];
}

export type BulkFileAction = "backup" | "download" | "remove_local" | "remove_remote";

export const DEFAULT_SYNC_RUNTIME_STATUS: SyncRuntimeStatus = {
  state: "offline",
  last_synced_at: null,
  last_error: null,
  pending_changes: 0,
  pending_uploads: 0,
  server_seq: 0,
};

function buildStorageItemsQuery(
  kind?: FileKind | null,
  location?: StorageLocation | null
): string {
  const params = new URLSearchParams();
  if (kind) params.set("kind", kind);
  if (location) params.set("location", location);
  const qs = params.toString();
  return qs ? `?${qs}` : "";
}

export const syncApi = {
  getSyncConfig: async (): Promise<SyncConfig | null> => {
    if (!isTauri) return null;
    return tauriInvoke<SyncConfig>("get_sync_config");
  },

  saveSyncConfig: async (config: SyncConfig): Promise<SyncConfig | null> => {
    if (!isTauri) return null;
    return tauriInvoke<SyncConfig>("save_sync_config", { config });
  },

  testServerConnection: async (
    serverUrl: string,
    authToken?: string | null
  ): Promise<SyncStatusInfo | null> => {
    if (!isTauri) return null;
    return tauriInvoke<SyncStatusInfo>("test_server_connection", {
      serverUrl,
      authToken: authToken ?? null,
    });
  },

  triggerSyncNow: async (): Promise<SyncRuntimeStatus | null> => {
    if (!isTauri) return null;
    return tauriInvoke<SyncRuntimeStatus>("trigger_sync_now");
  },

  getSyncStatus: async (): Promise<SyncRuntimeStatus> => {
    if (isTauri) {
      return tauriInvoke<SyncRuntimeStatus>("get_sync_status");
    }
    const info = await apiFetch<SyncStatusInfo>("/api/sync/status");
    return {
      state: "synced",
      last_synced_at: null,
      last_error: null,
      pending_changes: info.pending_local_changes,
      pending_uploads: 0,
      server_seq: info.server_seq,
    };
  },

  listStorageItems: async (
    kind?: FileKind | null,
    location?: StorageLocation | null
  ): Promise<StorageItem[]> => {
    if (isTauri) {
      return tauriInvoke<StorageItem[]>("list_storage_items", {
        kind: kind ?? null,
        location: location ?? null,
      });
    }
    return apiFetch<StorageItem[]>(`/api/storage/items${buildStorageItemsQuery(kind, location)}`);
  },

  getStorageSummary: async (): Promise<StorageSummary> => {
    if (isTauri) {
      return tauriInvoke<StorageSummary>("get_storage_summary");
    }
    return apiFetch<StorageSummary>("/api/storage/summary");
  },

  bulkBackupFiles: async (items: BulkFileRef[]): Promise<BulkFileResult> => {
    if (!isTauri) {
      throw new Error("Bulk backup is only available in the desktop app.");
    }
    return tauriInvoke<BulkFileResult>("bulk_backup_files", { items });
  },

  bulkDownloadFiles: async (items: BulkFileRef[]): Promise<BulkFileResult> => {
    if (!isTauri) {
      throw new Error("Bulk download is only available in the desktop app.");
    }
    return tauriInvoke<BulkFileResult>("bulk_download_files", { items });
  },

  bulkRemoveLocalFiles: async (items: BulkFileRef[]): Promise<BulkFileResult> => {
    if (!isTauri) {
      throw new Error("Removing local copies is only available in the desktop app.");
    }
    return tauriInvoke<BulkFileResult>("bulk_remove_local_files", { items });
  },

  bulkRemoveRemoteFiles: async (items: BulkFileRef[]): Promise<BulkFileResult> => {
    if (isTauri) {
      return tauriInvoke<BulkFileResult>("bulk_remove_remote_files", { items });
    }
    const result: BulkFileResult = { succeeded: [], skipped: [], failed: [] };
    for (const item of items) {
      try {
        await apiFetch<{ ok: boolean }>(
          `/api/storage/files/${encodeURIComponent(item.kind)}/${encodeURIComponent(item.id)}`,
          { method: "DELETE" }
        );
        result.succeeded.push(item.id);
      } catch (e) {
        result.failed.push({
          kind: item.kind,
          id: item.id,
          error: e instanceof Error ? e.message : String(e),
        });
      }
    }
    return result;
  },
};
