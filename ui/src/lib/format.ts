import type { EmploymentType, JobStatus } from "./api";

export function formatSalary(
  min: number | null,
  max: number | null,
  currency: string
): string {
  if (min === null && max === null) return "Competitive";
  const cur = currency || "INR";
  if (cur === "INR") {
    const fmt = (v: number) => `₹${(v / 100000).toFixed(1).replace(/\.0$/, "")}L`;
    if (min !== null && max !== null) return `${fmt(min)} - ${fmt(max)}`;
    return min !== null ? `${fmt(min)}+` : `Up to ${fmt(max ?? 0)}`;
  }
  if (min !== null && max !== null) {
    return `${cur} ${min.toLocaleString()} - ${max.toLocaleString()}`;
  }
  return `${cur} ${(min ?? max ?? 0).toLocaleString()}`;
}

export function formatDate(iso: string): string {
  try {
    return new Date(iso).toLocaleDateString(undefined, {
      month: "short",
      day: "numeric",
      year: "numeric",
    });
  } catch {
    return iso;
  }
}

export function formatTimestamp(
  iso: string | null,
  options?: { includeYear?: boolean; emptyLabel?: string }
): string {
  const emptyLabel = options?.emptyLabel ?? "";
  if (!iso) return emptyLabel;
  try {
    const date = new Date(iso);
    if (Number.isNaN(date.getTime())) return iso;
    return date.toLocaleString(undefined, {
      month: "short",
      day: "numeric",
      ...(options?.includeYear ? { year: "numeric" } : {}),
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return iso;
  }
}

export function formatSize(bytes: number | null): string {
  if (!bytes) return "";
  if (bytes < 1024) return `${bytes} B`;
  return `${Math.round(bytes / 1024)} KB`;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unitIdx = 0;
  while (value >= 1024 && unitIdx < units.length - 1) {
    value /= 1024;
    unitIdx += 1;
  }
  return `${value >= 10 ? value.toFixed(1).replace(/\.0$/, "") : value.toFixed(2).replace(/\.?0+$/, "")} ${units[unitIdx]}`;
}

export function employmentLabel(t: EmploymentType): string {
  switch (t) {
    case "full_time":
      return "Full-time";
    case "contract":
      return "Contract";
    case "part_time":
      return "Part-time";
    case "internship":
      return "Internship";
  }
}

export function jobStatusBadgeClass(status: JobStatus): string {
  switch (status) {
    case "open":
      return "bg-surface-0 text-blue";
    case "closed":
      return "bg-red/15 text-red";
    case "draft":
      return "bg-yellow/15 text-yellow";
    case "archived":
      return "bg-surface-1 text-overlay-0";
  }
}

export function parseTags(tags: string | null, limit?: number): string[] {
  if (!tags) return [];
  const parsed = tags
    .split(",")
    .map((t) => t.trim())
    .filter(Boolean);
  return limit !== undefined ? parsed.slice(0, limit) : parsed;
}

export function formatError(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function formatParseMethod(method: string | null | undefined): string {
  switch (method) {
    case "ocria-nano":
      return "OCRia-nano";
    case "tesseract":
      return "Tesseract";
    case "indra-ocr":
      return "Indra OCR";
    case "manual":
      return "Edited";
    case "digital":
    case "off":
    case undefined:
    case null:
    case "":
      return "Digital";
    default:
      return method;
  }
}

export function isSafeHttpUrl(url: string | null | undefined): boolean {
  if (!url) return false;
  const trimmed = url.trim();
  if (!trimmed) return false;
  try {
    const parsed = new URL(trimmed);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}
