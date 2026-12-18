import type {
  CalendarEventItem,
  CalendarEventType,
  CommitResumeItem,
  PreviewIngestResult,
  ResumePreviewItem,
} from "./api";

export type AppTab = "overview" | "pipeline" | "calendar" | "talent_pool" | "clients" | "settings";
export type InspectorEntity = "talent" | "job" | "client" | "event";
export type InspectorTab = "summary" | "cv_text" | "submissions";

export interface EditablePreviewItem extends ResumePreviewItem {
  selected: boolean;
  update_if_duplicate: boolean;
}

export interface ReviewModalState {
  items: EditablePreviewItem[];
  errors: string[];
}

export interface SubmitModalState {
  candidateId: number;
  candidateIds?: number[];
  candidateName: string;
}

export interface CalendarModalState {
  event?: CalendarEventItem;
  defaultStartsAt?: string;
  defaultEventType?: CalendarEventType;
  candidateProfileId?: number | null;
  candidateName?: string | null;
  jobId?: number | null;
  clientId?: number | null;
}

export interface NoticeState {
  kind: "info" | "success" | "error";
  message: string;
}

export function isSupportedResumeName(name: string): boolean {
  const lower = name.toLowerCase();
  return (
    lower.endsWith(".pdf") ||
    lower.endsWith(".docx") ||
    lower.endsWith(".doc") ||
    lower.endsWith(".rtf") ||
    lower.endsWith(".zip")
  );
}

export function isSingleIngestableName(name: string): boolean {
  const lower = name.toLowerCase();
  return lower.endsWith(".pdf") || lower.endsWith(".docx") || lower.endsWith(".doc") || lower.endsWith(".rtf");
}

export function omitKey<T>(record: Record<number, T>, id: number): Record<number, T> {
  const { [id]: _, ...rest } = record;
  return rest;
}

export function removeTabId(
  ids: number[],
  targetId: number,
  activeId: number | null
): { nextIds: number[]; nextActive: number | null } {
  const idx = ids.indexOf(targetId);
  if (idx === -1) {
    return { nextIds: ids, nextActive: activeId };
  }
  const nextIds = ids.filter((id) => id !== targetId);
  const nextActive =
    activeId === targetId ? (nextIds[idx] ?? nextIds[idx - 1] ?? null) : activeId;
  return { nextIds, nextActive };
}

export function toEditablePreviewItems(preview: PreviewIngestResult): EditablePreviewItem[] {
  return preview.items.map((item) => ({
    ...item,
    email: item.email ?? "",
    phone: item.phone ?? "",
    current_title: item.current_title ?? "",
    selected: item.status === "ready" || item.status === "missing_email",
    update_if_duplicate: false,
  }));
}

export function toAutoCommitItems(items: EditablePreviewItem[]): CommitResumeItem[] {
  return items
    .filter((i) => i.selected && i.status !== "error")
    .map((i) => ({
      staged_path: i.staged_path,
      file_name: i.file_name,
      first_name: i.first_name.trim() || "Candidate",
      last_name: i.last_name.trim(),
      email: i.email?.trim() || null,
      phone: i.phone?.trim() || null,
      linkedin_url: i.linkedin_url?.trim() || null,
      current_title: i.current_title?.trim() || null,
      current_company: i.current_company?.trim() || null,
      location: i.location?.trim() || null,
      highest_education: i.highest_education?.trim() || null,
      educations: i.educations ?? [],
      experiences: i.experiences ?? [],
      total_experience_years: i.total_experience_years ?? null,
      additional_links: i.additional_links ?? [],
      certifications: i.certifications ?? [],
      languages: i.languages ?? [],
      tags: i.tags.trim() || null,
      update_if_duplicate: false,
      raw_text: i.raw_text || null,
    }));
}
