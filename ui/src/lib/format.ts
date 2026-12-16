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
    return min !== null ? `${fmt(min)}+` : `Up to ${fmt(max!)}`;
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

export function formatSize(bytes: number | null): string {
  if (!bytes) return "";
  if (bytes < 1024) return `${bytes} B`;
  return `${Math.round(bytes / 1024)} KB`;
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
