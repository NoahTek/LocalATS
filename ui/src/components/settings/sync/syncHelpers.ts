import type {
  DefaultStorageMode,
  SyncConflictRecord,
  SyncConnectionState,
  SyncStatusInfo,
} from "../../../lib/api";

export type IntervalOption = {
  value: number;
  label: string;
};

export type StorageModeOption = {
  value: DefaultStorageMode;
  label: string;
};

export type TestResult =
  | { ok: true; info: SyncStatusInfo }
  | { ok: false; error: string };

export const intervalOptions: IntervalOption[] = [
  { value: 30, label: "Every 30 seconds" },
  { value: 60, label: "Every 1 minute" },
  { value: 300, label: "Every 5 minutes" },
  { value: 900, label: "Every 15 minutes" },
];

export const storageModeOptions: StorageModeOption[] = [
  { value: "local_only", label: "Local only" },
  { value: "both", label: "Both (local + server)" },
  {
    value: "server_only",
    label: "Server only (delete local after verified upload)",
  },
];

export function sanitizeInterval(value: number): number {
  return Number.isFinite(value) && value > 0 ? Math.floor(value) : 60;
}

export function buildIntervalSelectOptions(
  syncIntervalSecs: number
): Array<{ value: string; label: string }> {
  const knownInterval = intervalOptions.some(
    (opt) => opt.value === syncIntervalSecs
  );
  return [
    ...intervalOptions.map((opt) => ({
      value: String(opt.value),
      label: opt.label,
    })),
    ...(knownInterval
      ? []
      : [
          {
            value: String(syncIntervalSecs),
            label: `Every ${syncIntervalSecs} seconds`,
          },
        ]),
  ];
}

export function conflictKey(c: SyncConflictRecord): string {
  return `${c.table}:${c.record_id}`;
}

export function canMergeConflict(conflict: SyncConflictRecord): boolean {
  if (conflict.direction === "pull") return false;
  if (conflict.reason !== "unique_constraint_conflict") return false;
  return (
    conflict.table === "tags" ||
    conflict.table === "candidate_sources" ||
    conflict.table === "candidate_profiles" ||
    conflict.table === "job_applications"
  );
}

export function canKeepBothConflict(conflict: SyncConflictRecord): boolean {
  return (
    conflict.direction !== "pull" &&
    conflict.reason === "unique_constraint_conflict" &&
    conflict.table === "candidate_profiles"
  );
}

export function stateLabel(state: SyncConnectionState): string {
  switch (state) {
    case "synced":
      return "Synced";
    case "connected_syncing":
      return "Syncing";
    case "error":
      return "Error";
    case "offline":
    default:
      return "Offline";
  }
}

export function stateBadgeClass(state: SyncConnectionState): string {
  switch (state) {
    case "synced":
      return "bg-green/15 text-green";
    case "connected_syncing":
      return "bg-blue/15 text-blue";
    case "error":
      return "bg-red/15 text-red";
    case "offline":
    default:
      return "bg-surface-1 text-subtext-0";
  }
}
