export const UI_PREF_KEYS = {
  showCollapsedInspectorTabs: "localats.showCollapsedInspectorTabs",
  clientsPanelCollapsed: "localats.clientsPanelCollapsed",
  unscheduledPanelCollapsed: "localats.unscheduledPanelCollapsed",
} as const;

export function readBoolPref(key: string, defaultValue: boolean): boolean {
  if (typeof localStorage === "undefined") return defaultValue;
  try {
    const raw = localStorage.getItem(key);
    if (raw === null) return defaultValue;
    return raw === "true";
  } catch {
    return defaultValue;
  }
}

export function writeBoolPref(key: string, value: boolean): void {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(key, String(value));
  } catch {
    // ignore storage errors
  }
}
