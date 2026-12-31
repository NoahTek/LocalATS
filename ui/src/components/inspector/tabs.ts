import type { CalendarEventItem } from "../../lib/api";
import type { InspectorEntity } from "../../lib/state.svelte";

export interface InspectorCategoryItem {
  id: InspectorEntity;
  label: string;
  count: number;
}

export interface InspectorTabItem {
  id: string;
  label: string;
  active: boolean;
  open: () => void;
  close: () => void;
}

export interface InspectorTabSource {
  inspectorEntity: InspectorEntity;
  openTalentIds: string[];
  openJobIds: string[];
  openClientIds: string[];
  openEventIds: string[];
  selectedCandidateId: string | null;
  inspectedJobId: string | null;
  inspectedClientId: string | null;
  inspectedEventId: string | null;
  candidateDetailsCache: Record<string, { profile: { first_name: string; last_name: string } } | undefined>;
  talentPool: { id: string; first_name: string; last_name: string }[];
  boardCards: { candidate_profile_id: string; full_name: string }[];
  allJobsCache: Record<string, { title: string } | undefined>;
  jobs: { id: string; title: string }[];
  clients: { id: string; name: string }[];
  eventCache: Record<string, CalendarEventItem | undefined>;
  openCandidateTab: (id: string, opts?: { focus?: boolean }) => unknown;
  closeCandidateTab: (id: string) => void;
  openJobTab: (id: string, opts?: { focus?: boolean }) => unknown;
  closeJobTab: (id: string) => void;
  openClientTab: (id: string, opts?: { focus?: boolean }) => unknown;
  closeClientTab: (id: string) => void;
  openEventTab: (ev: CalendarEventItem, opts?: { focus?: boolean }) => unknown;
  closeEventTab: (id: string) => void;
}

export function buildVisibleCategories(source: Pick<
  InspectorTabSource,
  "openTalentIds" | "openJobIds" | "openClientIds" | "openEventIds"
>): InspectorCategoryItem[] {
  const items: InspectorCategoryItem[] = [];
  if (source.openTalentIds.length > 0) {
    items.push({ id: "talent", label: "Talent", count: source.openTalentIds.length });
  }
  if (source.openJobIds.length > 0) {
    items.push({ id: "job", label: "Job", count: source.openJobIds.length });
  }
  if (source.openClientIds.length > 0) {
    items.push({ id: "client", label: "Client", count: source.openClientIds.length });
  }
  if (source.openEventIds.length > 0) {
    items.push({ id: "event", label: "Event", count: source.openEventIds.length });
  }
  return items;
}

export function candidateTabLabel(
  id: string,
  source: Pick<InspectorTabSource, "candidateDetailsCache" | "talentPool" | "boardCards">
): string {
  const cached = source.candidateDetailsCache[id]?.profile;
  if (cached) return `${cached.first_name} ${cached.last_name}`.trim();
  const pool = source.talentPool.find((c) => c.id === id);
  if (pool) return `${pool.first_name} ${pool.last_name}`.trim();
  const card = source.boardCards.find((c) => c.candidate_profile_id === id);
  return card?.full_name ?? `Candidate #${id}`;
}

export function jobTabLabel(
  id: string,
  source: Pick<InspectorTabSource, "allJobsCache" | "jobs">
): string {
  return (
    source.allJobsCache[id]?.title ??
    source.jobs.find((j) => j.id === id)?.title ??
    `Job #${id}`
  );
}

export function clientTabLabel(
  id: string,
  source: Pick<InspectorTabSource, "clients">
): string {
  return source.clients.find((c) => c.id === id)?.name ?? `Client #${id}`;
}

export function eventTabLabel(
  id: string,
  source: Pick<InspectorTabSource, "eventCache">
): string {
  return source.eventCache[id]?.title ?? `Event #${id}`;
}

export function buildActiveEntityTabs(source: InspectorTabSource): InspectorTabItem[] {
  if (source.inspectorEntity === "talent") {
    return source.openTalentIds.map((id) => ({
      id,
      label: candidateTabLabel(id, source),
      active: source.selectedCandidateId === id,
      open: () => void source.openCandidateTab(id, { focus: true }),
      close: () => source.closeCandidateTab(id),
    }));
  }
  if (source.inspectorEntity === "job") {
    return source.openJobIds.map((id) => ({
      id,
      label: jobTabLabel(id, source),
      active: source.inspectedJobId === id,
      open: () => void source.openJobTab(id, { focus: true }),
      close: () => source.closeJobTab(id),
    }));
  }
  if (source.inspectorEntity === "client") {
    return source.openClientIds.map((id) => ({
      id,
      label: clientTabLabel(id, source),
      active: source.inspectedClientId === id,
      open: () => void source.openClientTab(id, { focus: true }),
      close: () => source.closeClientTab(id),
    }));
  }
  if (source.inspectorEntity === "event") {
    return source.openEventIds.map((id) => ({
      id,
      label: eventTabLabel(id, source),
      active: source.inspectedEventId === id,
      open: () => {
        const ev = source.eventCache[id];
        if (ev) source.openEventTab(ev, { focus: true });
      },
      close: () => source.closeEventTab(id),
    }));
  }
  return [];
}

export function handleHorizontalWheel(e: WheelEvent) {
  if (e.deltaY !== 0 && e.deltaX === 0) {
    e.preventDefault();
    (e.currentTarget as HTMLElement).scrollLeft += e.deltaY;
  }
}

export function handleTablistKeydown(e: KeyboardEvent) {
  if (
    e.key !== "ArrowLeft" &&
    e.key !== "ArrowRight" &&
    e.key !== "Home" &&
    e.key !== "End"
  ) {
    return;
  }
  const tablist = e.currentTarget as HTMLElement | null;
  const tabs = Array.from(
    tablist?.querySelectorAll<HTMLButtonElement>('[role="tab"]:not([disabled])') ?? []
  );
  if (tabs.length === 0) return;
  const currentIndex = tabs.indexOf(document.activeElement as HTMLButtonElement);
  if (currentIndex === -1) return;
  e.preventDefault();
  let nextIndex = currentIndex;
  if (e.key === "ArrowRight") {
    nextIndex = (currentIndex + 1) % tabs.length;
  } else if (e.key === "ArrowLeft") {
    nextIndex = (currentIndex - 1 + tabs.length) % tabs.length;
  } else if (e.key === "Home") {
    nextIndex = 0;
  } else if (e.key === "End") {
    nextIndex = tabs.length - 1;
  }
  tabs[nextIndex]?.focus();
}
