import type { FileKind, StorageAuditStatus, StorageItem, StorageLocation } from "../../lib/api";

export type LocationFilter = "all" | "has_local" | "has_remote" | StorageLocation;
export type KindFilter = "all" | FileKind;
export type SortKey = "uploaded_at" | "file_size" | "location";

export const LOCATION_ORDER: Record<StorageLocation, number> = {
  pending: 0,
  local: 1,
  both: 2,
  server: 3,
};

export const LOCATION_BADGES: Record<StorageLocation, { label: string; badgeClass: string }[]> = {
  local: [
    {
      label: "Local",
      badgeClass: "bg-blue/15 text-blue border border-blue/30",
    },
  ],
  server: [
    {
      label: "Server",
      badgeClass: "bg-mauve/15 text-mauve border border-mauve/30",
    },
  ],
  both: [
    {
      label: "Local",
      badgeClass: "bg-blue/15 text-blue border border-blue/30",
    },
    {
      label: "Server",
      badgeClass: "bg-mauve/15 text-mauve border border-mauve/30",
    },
  ],
  pending: [
    {
      label: "Pending",
      badgeClass: "bg-yellow/15 text-yellow border border-yellow/30",
    },
  ],
};

export const LOCATION_FILTERS: { value: LocationFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "has_local", label: "Local" },
  { value: "has_remote", label: "Server" },
  { value: "both", label: "Both" },
  { value: "pending", label: "Pending" },
];

export const AUDIT_STATUS_LABELS: Record<StorageAuditStatus, { label: string; badgeClass: string }> = {
  present: {
    label: "OK",
    badgeClass: "bg-green/15 text-green border border-green/30",
  },
  missing: {
    label: "Missing",
    badgeClass: "bg-red/15 text-red border border-red/30",
  },
  size_mismatch: {
    label: "Size mismatch",
    badgeClass: "bg-yellow/15 text-yellow border border-yellow/30",
  },
  sha256_mismatch: {
    label: "Hash mismatch",
    badgeClass: "bg-red/15 text-red border border-red/30",
  },
};

export const KIND_FILTERS: { value: KindFilter; label: string }[] = [
  { value: "all", label: "All types" },
  { value: "resume", label: "Resume" },
  { value: "job_attachment", label: "Job attachment" },
];

export const SORT_OPTIONS: { value: SortKey; label: string }[] = [
  { value: "uploaded_at", label: "Uploaded date" },
  { value: "file_size", label: "Size" },
  { value: "location", label: "Storage" },
];

export function itemKey(item: Pick<StorageItem, "kind" | "id">): string {
  return `${item.kind}:${item.id}`;
}

export function parseUtcTimestamp(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const iso = trimmed.replace(" ", "T");
  const normalized =
    /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?$/.test(iso)
      ? `${iso}Z`
      : iso;
  const parsed = Date.parse(normalized);
  return Number.isNaN(parsed) ? null : parsed;
}

export function formatUploadedDate(raw: string): string {
  const ts = parseUtcTimestamp(raw);
  if (ts === null) return raw.trim() || "—";
  try {
    return new Date(ts).toLocaleDateString(undefined, {
      month: "short",
      day: "numeric",
      year: "numeric",
    });
  } catch {
    return raw.trim() || "—";
  }
}
