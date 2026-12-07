import type { CalendarEventType } from "./api";

export const typeLabel: Record<CalendarEventType, string> = {
  interview: "Interview",
  follow_up: "Follow-up",
  deadline: "Deadline",
  other: "Other",
};

export const typeBadgeClass: Record<CalendarEventType, string> = {
  interview: "border-yellow/40 bg-yellow/15 text-yellow",
  follow_up: "border-sky/40 bg-sky/15 text-sky",
  deadline: "border-peach/40 bg-peach/15 text-peach",
  other: "border-mauve/40 bg-mauve/15 text-mauve",
};

export const typeDotClass: Record<CalendarEventType, string> = {
  interview: "bg-yellow",
  follow_up: "bg-sky",
  deadline: "bg-peach",
  other: "bg-mauve",
};

export function startOfDay(d: Date): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate(), 0, 0, 0, 0);
}

export function addDays(d: Date, days: number): Date {
  const copy = new Date(d);
  copy.setDate(copy.getDate() + days);
  return copy;
}

export function startOfWeekMonday(d: Date): Date {
  const day = d.getDay();
  const diff = day === 0 ? -6 : 1 - day;
  return startOfDay(addDays(d, diff));
}

export function dateKey(d: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function isSameDay(a: Date, b: Date): boolean {
  return (
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate()
  );
}

export function formatTime(iso: string): string {
  return new Intl.DateTimeFormat(undefined, {
    hour: "numeric",
    minute: "2-digit",
  }).format(new Date(iso));
}
