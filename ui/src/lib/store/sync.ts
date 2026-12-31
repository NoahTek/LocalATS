import {
  api,
  isTauri,
  type BulkFileAction,
  type BulkFileRef,
  type BulkFileResult,
  type FileKind,
  type SaveSyncConfigRequest,
  type StorageAuditReport,
  type StorageItem,
  type StorageLocation,
  type StorageRepairReport,
  type StorageSummary,
  type SyncConfig,
  type SyncConflictRecord,
  type SyncConflictResolution,
  type SyncRuntimeStatus,
  type SyncStatusInfo,
} from "../api";
import { formatError } from "../format";
import type { NoticeState } from "../store-types";

export interface SyncStoreContext {
  syncConfig: SyncConfig | null;
  syncStatus: SyncRuntimeStatus;
  syncConflicts: SyncConflictRecord[];
  storageItems: StorageItem[];
  storageSummary: StorageSummary | null;
  loadingStorage: boolean;
  syncBusy: boolean;
  lastBulkResult: BulkFileResult | null;
  localAudit?: StorageAuditReport | null;
  serverAudit?: StorageAuditReport | null;
  auditingStorage?: boolean;
  repairingStorage?: boolean;
  lastRepairReport?: StorageRepairReport | null;
  showNotice(kind: NoticeState["kind"], message: string, autoHideMs?: number): void;
}

const unlistenByContext = new WeakMap<object, () => void>();
const initPromiseByContext = new WeakMap<object, Promise<void>>();
const storageReqIdByContext = new WeakMap<object, number>();
const lastFilterByContext = new WeakMap<
  object,
  { kind?: FileKind | null; location?: StorageLocation | null }
>();

export async function initSyncStore(ctx: SyncStoreContext): Promise<void> {
  const existing = initPromiseByContext.get(ctx);
  if (existing) return existing;

  let initialized = false;
  const task = (async () => {
    if (isTauri && !unlistenByContext.has(ctx)) {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const unlisten = await listen<SyncRuntimeStatus>("sync:status", (event) => {
          ctx.syncStatus = event.payload;
          void loadSyncConflicts(ctx);
        });
        unlistenByContext.set(ctx, unlisten);
      } catch (e) {
        ctx.showNotice("error", `Failed to subscribe to sync status: ${formatError(e)}`);
      }
    }

    let statusOk = false;
    const [config] = await Promise.all([
      loadSyncConfig(ctx),
      api
        .getSyncStatus()
        .then((status) => {
          ctx.syncStatus = status;
          statusOk = true;
        })
        .catch(() => {
          // Non-fatal during initial bootstrap (e.g. before server auth prompt).
        }),
      isTauri ? loadSyncConflicts(ctx) : Promise.resolve([]),
    ]);

    initialized = isTauri ? config !== null && statusOk : statusOk;
  })();

  initPromiseByContext.set(ctx, task);
  try {
    await task;
  } catch (e) {
    initPromiseByContext.delete(ctx);
    throw e;
  }
  if (!initialized) {
    initPromiseByContext.delete(ctx);
  }
}

export function disposeSyncStore(ctx: SyncStoreContext): void {
  const unlisten = unlistenByContext.get(ctx);
  if (unlisten) {
    unlisten();
    unlistenByContext.delete(ctx);
  }
  initPromiseByContext.delete(ctx);
}

export async function loadSyncConfig(ctx: SyncStoreContext): Promise<SyncConfig | null> {
  try {
    const config = await api.getSyncConfig();
    ctx.syncConfig = config;
    return config;
  } catch (e) {
    ctx.showNotice("error", `Failed to load sync configuration: ${formatError(e)}`);
    return null;
  }
}

export async function loadSyncConflicts(
  ctx: SyncStoreContext
): Promise<SyncConflictRecord[]> {
  if (!isTauri) {
    ctx.syncConflicts = [];
    return [];
  }
  try {
    const conflicts = await api.listSyncConflicts();
    ctx.syncConflicts = conflicts;
    return conflicts;
  } catch {
    return ctx.syncConflicts;
  }
}

export async function retrySyncConflict(
  ctx: SyncStoreContext,
  table: string,
  recordId: string
): Promise<boolean> {
  if (!isTauri) return false;
  try {
    const retried = await api.retrySyncConflict(table, recordId);
    await loadSyncConflicts(ctx);
    if (retried) {
      ctx.showNotice("success", "Sync conflict queued for retry.");
    } else {
      ctx.showNotice("info", "Sync conflict was already cleared or retried.");
    }
    return retried;
  } catch (e) {
    ctx.showNotice("error", `Failed to retry sync conflict: ${formatError(e)}`);
    return false;
  }
}

export async function resolveSyncConflict(
  ctx: SyncStoreContext,
  table: string,
  recordId: string,
  resolution: SyncConflictResolution,
  targetId?: string | null
): Promise<boolean> {
  if (!isTauri) return false;
  try {
    const resolved = await api.resolveSyncConflict(table, recordId, resolution, targetId);
    await loadSyncConflicts(ctx);
    if (resolved) {
      const label =
        resolution === "merge_into_existing"
          ? "Merged duplicate into existing record."
          : resolution === "keep_both_clear_email"
            ? "Cleared colliding email and queued candidate for sync."
            : "Discarded sync conflict.";
      ctx.showNotice("success", label);
    } else {
      ctx.showNotice("info", "Sync conflict was already resolved.");
    }
    return resolved;
  } catch (e) {
    ctx.showNotice("error", `Failed to resolve sync conflict: ${formatError(e)}`);
    return false;
  }
}

export async function saveSyncConfig(
  ctx: SyncStoreContext,
  config: SaveSyncConfigRequest
): Promise<SyncConfig | null> {
  ctx.syncBusy = true;
  try {
    const saved = await api.saveSyncConfig(config);
    ctx.syncConfig = saved;
    if (saved) {
      ctx.showNotice("success", "Sync settings saved.");
    }
    return saved;
  } catch (e) {
    ctx.showNotice("error", `Failed to save sync settings: ${formatError(e)}`);
    return null;
  } finally {
    ctx.syncBusy = false;
  }
}

export async function testServerConnection(
  ctx: SyncStoreContext,
  serverUrl: string,
  authToken?: string | null
): Promise<SyncStatusInfo | null> {
  ctx.syncBusy = true;
  try {
    const result = await api.testServerConnection(serverUrl, authToken);
    if (result) {
      ctx.showNotice(
        "success",
        result.pending_local_changes > 0
          ? `Connected to server (${result.pending_local_changes} pending).`
          : "Connected to server."
      );
    }
    return result;
  } catch (e) {
    ctx.showNotice("error", `Connection test failed: ${formatError(e)}`);
    return null;
  } finally {
    ctx.syncBusy = false;
  }
}

export async function triggerSyncNow(ctx: SyncStoreContext): Promise<SyncRuntimeStatus | null> {
  ctx.syncBusy = true;
  try {
    const status = await api.triggerSyncNow();
    if (status) {
      ctx.syncStatus = status;
      if (isTauri) {
        void loadSyncConflicts(ctx);
      }
      if (status.state === "error" && status.last_error) {
        ctx.showNotice("error", `Sync failed: ${status.last_error}`);
      } else {
        ctx.showNotice("success", "Sync complete.");
      }
    }
    return status;
  } catch (e) {
    ctx.showNotice("error", `Sync failed: ${formatError(e)}`);
    return null;
  } finally {
    ctx.syncBusy = false;
  }
}

export async function loadStorage(
  ctx: SyncStoreContext,
  kind?: FileKind | null,
  location?: StorageLocation | null
): Promise<void> {
  const reqId = (storageReqIdByContext.get(ctx) ?? 0) + 1;
  storageReqIdByContext.set(ctx, reqId);
  lastFilterByContext.set(ctx, { kind, location });
  ctx.loadingStorage = true;
  try {
    const [items, summary] = await Promise.all([
      api.listStorageItems(kind, location),
      api.getStorageSummary(),
    ]);
    if (storageReqIdByContext.get(ctx) !== reqId) return;
    ctx.storageItems = items;
    ctx.storageSummary = summary;
  } catch (e) {
    if (storageReqIdByContext.get(ctx) !== reqId) return;
    ctx.showNotice("error", `Failed to load storage items: ${formatError(e)}`);
  } finally {
    if (storageReqIdByContext.get(ctx) === reqId) {
      ctx.loadingStorage = false;
    }
  }
}

const BULK_ACTION_LABELS: Record<BulkFileAction, string> = {
  backup: "Backed up",
  download: "Downloaded",
  remove_local: "Removed local copy of",
  remove_remote: "Removed server copy of",
};

export async function runBulkFileAction(
  ctx: SyncStoreContext,
  action: BulkFileAction,
  items: BulkFileRef[]
): Promise<BulkFileResult | null> {
  if (items.length === 0) return null;
  ctx.syncBusy = true;
  try {
    let result: BulkFileResult;
    switch (action) {
      case "backup":
        result = await api.bulkBackupFiles(items);
        break;
      case "download":
        result = await api.bulkDownloadFiles(items);
        break;
      case "remove_local":
        result = await api.bulkRemoveLocalFiles(items);
        break;
      case "remove_remote":
        result = await api.bulkRemoveRemoteFiles(items);
        break;
    }
    ctx.lastBulkResult = result;

    const lastFilter = lastFilterByContext.get(ctx);
    await loadStorage(ctx, lastFilter?.kind, lastFilter?.location);

    const okCount = result.succeeded.length;
    const skipCount = result.skipped.length;
    const failCount = result.failed.length;
    const parts = [`${BULK_ACTION_LABELS[action]} ${okCount} file${okCount === 1 ? "" : "s"}`];
    if (skipCount > 0) parts.push(`${skipCount} skipped`);
    if (failCount > 0) parts.push(`${failCount} failed`);
    ctx.showNotice(failCount > 0 ? "error" : "success", `${parts.join(", ")}.`);

    return result;
  } catch (e) {
    ctx.showNotice("error", `Bulk file action failed: ${formatError(e)}`);
    return null;
  } finally {
    ctx.syncBusy = false;
  }
}

function summarizeAuditReport(label: string, report: StorageAuditReport): string {
  const issues: string[] = [];
  if (report.missing_count > 0) issues.push(`${report.missing_count} missing`);
  if (report.mismatch_count > 0) issues.push(`${report.mismatch_count} mismatched`);
  if (report.orphaned_count > 0) issues.push(`${report.orphaned_count} orphaned`);
  return issues.length === 0
    ? `${label}: OK (${report.present_count} verified)`
    : `${label}: ${issues.join(", ")}`;
}

async function executeStorageAudit(
  ctx: SyncStoreContext,
  target: "local" | "server" | "both" = "both",
  options: { silent?: boolean } = {}
): Promise<{ hasError: boolean; hasIssues: boolean; summary: string }> {
  const effectiveTarget: "local" | "server" | "both" = isTauri ? target : "server";
  const checkLocal = effectiveTarget === "local" || effectiveTarget === "both";
  const checkServer = effectiveTarget === "server" || effectiveTarget === "both";

  ctx.auditingStorage = true;
  try {
    const tasks: Array<{ scope: "local" | "server"; promise: Promise<StorageAuditReport> }> = [];
    if (checkLocal) {
      tasks.push({ scope: "local", promise: api.auditLocalStorage() });
    }
    if (checkServer) {
      tasks.push({ scope: "server", promise: api.auditServerStorage() });
    }

    const settled = await Promise.allSettled(tasks.map((t) => t.promise));
    const parts: string[] = [];
    let hasError = false;
    let hasIssues = false;

    for (let i = 0; i < tasks.length; i++) {
      const { scope } = tasks[i];
      const label = scope === "local" ? "Local" : "Server";
      const outcome = settled[i];
      if (outcome.status === "fulfilled") {
        const report = outcome.value;
        if (scope === "local") ctx.localAudit = report;
        else ctx.serverAudit = report;
        if (report.missing_count > 0 || report.mismatch_count > 0 || report.orphaned_count > 0) {
          hasIssues = true;
        }
        parts.push(summarizeAuditReport(label, report));
      } else {
        hasError = true;
        parts.push(`${label} audit failed: ${formatError(outcome.reason)}`);
      }
    }

    const summary = `Storage audit — ${parts.join("; ")}.`;
    if (!options.silent) {
      ctx.showNotice(hasError || hasIssues ? "error" : "success", summary);
    }
    return { hasError, hasIssues, summary };
  } finally {
    ctx.auditingStorage = false;
  }
}

export async function runStorageAudit(
  ctx: SyncStoreContext,
  target: "local" | "server" | "both" = "both"
): Promise<void> {
  await executeStorageAudit(ctx, target);
}

export async function runStorageRepair(
  ctx: SyncStoreContext,
  options: { scope?: "local" | "server" | "both"; deleteOrphans?: boolean } = {}
): Promise<StorageRepairReport | null> {
  const effectiveScope: "local" | "server" | "both" =
    options.scope ?? (isTauri ? "both" : "server");

  ctx.repairingStorage = true;
  try {
    let report: StorageRepairReport;
    if (isTauri) {
      report = await api.repairStorage({
        scope: effectiveScope,
        deleteOrphans: options.deleteOrphans ?? false,
      });
    } else if (options.deleteOrphans && ctx.serverAudit?.orphaned_files.length) {
      const cleanup = await api.cleanupServerOrphans(
        ctx.serverAudit.orphaned_files.map((o) => ({ kind: o.kind, file_name: o.file_name })),
        false
      );
      report = { repaired: [], skipped: [], unrepairable: [], failed: [] };
      for (const entry of cleanup.entries) {
        if (entry.outcome === "repaired") report.repaired.push(entry);
        else if (entry.outcome === "skipped") report.skipped.push(entry);
        else if (entry.outcome === "unrepairable") report.unrepairable.push(entry);
        else report.failed.push(entry);
      }
    } else if (options.deleteOrphans) {
      report = { repaired: [], skipped: [], unrepairable: [], failed: [] };
      ctx.lastRepairReport = report;
      ctx.showNotice(
        "info",
        ctx.serverAudit
          ? "No orphaned server files found to delete."
          : "Run a storage audit first to detect orphaned server files."
      );
      return report;
    } else {
      report = { repaired: [], skipped: [], unrepairable: [], failed: [] };
      ctx.lastRepairReport = report;
      ctx.showNotice("info", "Cross-side blob repair is only available in the desktop app.");
      return report;
    }

    ctx.lastRepairReport = report;

    const lastFilter = lastFilterByContext.get(ctx);
    const [, auditResult] = await Promise.all([
      loadStorage(ctx, lastFilter?.kind, lastFilter?.location),
      executeStorageAudit(ctx, effectiveScope, { silent: true }),
    ]);

    const parts: string[] = [
      `${report.repaired.length} repaired`,
      `${report.skipped.length} skipped`,
      `${report.unrepairable.length} unrepairable`,
      `${report.failed.length} failed`,
    ];
    const hasError =
      report.failed.length > 0 ||
      report.unrepairable.length > 0 ||
      auditResult.hasError ||
      auditResult.hasIssues;
    const message =
      auditResult.hasError || auditResult.hasIssues
        ? `Storage repair — ${parts.join(", ")}. ${auditResult.summary}`
        : `Storage repair — ${parts.join(", ")}.`;
    ctx.showNotice(hasError ? "error" : "success", message);

    return report;
  } catch (e) {
    ctx.showNotice("error", `Storage repair failed: ${formatError(e)}`);
    return null;
  } finally {
    ctx.repairingStorage = false;
  }
}
