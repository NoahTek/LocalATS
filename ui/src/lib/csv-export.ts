import type { CandidatePoolEntry } from "./api";
import { saveTextFile } from "./download.ts";

export function csvEscape(value: string | number | null | undefined): string {
  const raw = value === null || value === undefined ? "" : String(value);
  const str =
    /^[=+\-@\t\r]/.test(raw) || /^[=+\-@]/.test(raw.trimStart()) ? `'${raw}` : raw;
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

  const saved = await saveTextFile({
    contents: csv,
    filename: suggestedName,
    mimeType: "text/csv;charset=utf-8;",
    tauriFilter: { name: "CSV", extensions: ["csv"] },
    pickerType: { description: "CSV File", accept: { "text/csv": [".csv"] } },
  });
  if (saved) {
    onSuccess(msg);
  }
}
