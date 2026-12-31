import type { CandidateProfile, Client, Job } from "../../lib/api";
import type { AppTab } from "../../lib/state.svelte";

export type CommandItem =
  | { kind: "candidate"; id: string; label: string; sub: string }
  | { kind: "job"; id: string; label: string; sub: string }
  | { kind: "client"; id: string; label: string; sub: string }
  | { kind: "nav"; tab: AppTab; label: string; sub: string };

export interface NavItem {
  tab: AppTab;
  label: string;
  sub: string;
}

export const LISTBOX_ID = "command-palette-listbox";

export const NAV_ITEMS: NavItem[] = [
  { tab: "overview", label: "Overview", sub: "Go to dashboard" },
  { tab: "pipeline", label: "Pipeline", sub: "Go to Kanban board" },
  { tab: "calendar", label: "Calendar", sub: "Go to schedule" },
  { tab: "talent_pool", label: "Talent Pool", sub: "Go to global bench" },
  { tab: "clients", label: "Clients & Jobs", sub: "Go to client accounts" },
  { tab: "storage", label: "Storage", sub: "Go to file storage" },
  { tab: "settings", label: "Settings", sub: "Go to preferences" },
];

export function matchJobs(jobs: Job[], query: string, limit = 5): Job[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  return jobs
    .filter(
      (j) =>
        j.title.toLowerCase().includes(q) ||
        (j.location && j.location.toLowerCase().includes(q)) ||
        j.status.toLowerCase().includes(q)
    )
    .slice(0, limit);
}

export function matchClients(clients: Client[], query: string, limit = 5): Client[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  return clients
    .filter(
      (c) =>
        c.name.toLowerCase().includes(q) ||
        (c.contact_email && c.contact_email.toLowerCase().includes(q)) ||
        (c.contact_name && c.contact_name.toLowerCase().includes(q))
    )
    .slice(0, limit);
}

export function matchNav(query: string): NavItem[] {
  const q = query.trim().toLowerCase();
  if (!q) return NAV_ITEMS;
  return NAV_ITEMS.filter(
    (n) =>
      n.label.toLowerCase().includes(q) ||
      n.sub.toLowerCase().includes(q)
  );
}

export function buildFlatItems(params: {
  candidateResults: CandidateProfile[];
  matchedJobs: Job[];
  matchedClients: Client[];
  matchedNav: NavItem[];
  clientNameById: Map<string, string>;
}): CommandItem[] {
  const { candidateResults, matchedJobs, matchedClients, matchedNav, clientNameById } = params;
  const items: CommandItem[] = [];
  for (const c of candidateResults) {
    const name = `${c.first_name} ${c.last_name}`.trim() || c.email || `Candidate #${c.id}`;
    const sub = [c.current_title, c.current_company].filter(Boolean).join(" @ ") || c.email || "";
    items.push({ kind: "candidate", id: c.id, label: name, sub });
  }
  for (const j of matchedJobs) {
    const clientName = clientNameById.get(j.client_id) ?? "";
    const sub = [clientName, j.location, j.status].filter(Boolean).join(" • ");
    items.push({ kind: "job", id: j.id, label: j.title, sub });
  }
  for (const cl of matchedClients) {
    const sub = [cl.contact_name, cl.contact_email, cl.status].filter(Boolean).join(" • ");
    items.push({ kind: "client", id: cl.id, label: cl.name, sub });
  }
  for (const n of matchedNav) {
    items.push({ kind: "nav", tab: n.tab, label: n.label, sub: n.sub });
  }
  return items;
}

export function optionId(item: CommandItem): string {
  if (item.kind === "nav") return `command-palette-option-nav-${item.tab}`;
  return `command-palette-option-${item.kind}-${item.id}`;
}

export function getNextCommandIndex(key: string, currentIndex: number, length: number): number | null {
  if (length <= 0) return null;
  if (key === "ArrowDown") return (currentIndex + 1) % length;
  if (key === "ArrowUp") return (currentIndex - 1 + length) % length;
  if (key === "Home") return 0;
  if (key === "End") return length - 1;
  return null;
}

export function getDialogFocusables(dialogEl: HTMLElement): HTMLElement[] {
  return Array.from(
    dialogEl.querySelectorAll<HTMLElement>(
      'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
    )
  ).filter((el) => el.offsetParent !== null || el.getClientRects().length > 0);
}
