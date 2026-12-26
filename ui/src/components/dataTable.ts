export const DATA_TABLE_SHELL_CLASS =
  "rounded-lg border border-surface-0 bg-mantle";

export const DATA_TABLE_HEADER_CLASS =
  "border-b border-surface-0 bg-crust text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase";

export function dataTableRowClass(options: {
  checked?: boolean;
  selected?: boolean;
  interactive?: boolean;
  layout?: "table" | "grid";
  gridColsClass?: string;
}): string {
  const {
    checked = false,
    selected = false,
    interactive = false,
    layout = "table",
    gridColsClass = "",
  } = options;

  const base =
    layout === "grid"
      ? `group relative grid items-center border-b border-surface-0 px-4 py-2.5 transition ${gridColsClass}`
      : "group transition";

  const cursor = interactive ? "cursor-pointer" : "";
  const surface = checked
    ? "bg-blue/12"
    : selected
      ? "bg-blue/8"
      : "hover:bg-surface-0/40";

  return [base, cursor, surface].filter(Boolean).join(" ");
}
