import { isTauri, type CandidatePoolEntry } from "./api";

function csvEscape(value: string | number | null | undefined): string {
  const str = value === null || value === undefined ? "" : String(value);
  if (/[",\r\n]/.test(str)) {
    return `"${str.replace(/"/g, '""')}"`;
  }
  return str;
}

export async function exportCandidatesCsv(
  selected: CandidatePoolEntry[],
  onSuccess: (message: string) => void
): Promise<void> {
  if (selected.length === 0) return;

  const headers = [
    "First Name",
    "Last Name",
    "Title",
    "Company",
    "Email",
    "Phone",
    "LinkedIn",
    "Source",
    "Skills & Tags",
    "Submissions",
    "Date Added",
  ];
  const rows = selected.map((c) =>
    [
      c.first_name,
      c.last_name,
      c.current_title,
      c.current_company,
      c.email,
      c.phone,
      c.linkedin_url,
      c.source,
      c.tags,
      c.submission_count,
      c.created_at,
    ]
      .map(csvEscape)
      .join(",")
  );
  const csv = [headers.join(","), ...rows].join("\r\n");
  const suggestedName = `localats-candidates-${new Date().toISOString().slice(0, 10)}.csv`;
  const msg = `Exported ${selected.length} candidate${selected.length === 1 ? "" : "s"} to CSV.`;

  if (isTauri) {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const { invoke } = await import("@tauri-apps/api/core");
    const chosenPath = await save({
      defaultPath: suggestedName,
      filters: [{ name: "CSV", extensions: ["csv"] }],
    });
    if (!chosenPath) return;
    await invoke("save_text_file", { path: chosenPath, contents: csv });
    onSuccess(msg);
    return;
  }

  const blob = new Blob([csv], { type: "text/csv;charset=utf-8;" });
  const picker = (
    window as unknown as {
      showSaveFilePicker?: (opts?: {
        suggestedName?: string;
        types?: { description?: string; accept: Record<string, string[]> }[];
      }) => Promise<{
        createWritable: () => Promise<{
          write: (data: Blob) => Promise<void>;
          close: () => Promise<void>;
        }>;
      }>;
    }
  ).showSaveFilePicker;

  if (picker) {
    try {
      const handle = await picker({
        suggestedName,
        types: [{ description: "CSV File", accept: { "text/csv": [".csv"] } }],
      });
      const writable = await handle.createWritable();
      await writable.write(blob);
      await writable.close();
      onSuccess(msg);
      return;
    } catch (e) {
      if (e instanceof DOMException && e.name === "AbortError") {
        return;
      }
    }
  }

  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = suggestedName;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
  onSuccess(msg);
}
