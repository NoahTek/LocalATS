export const JD_EXTENSIONS = [
  "pdf",
  "docx",
  "doc",
  "txt",
  "md",
  "png",
  "jpg",
  "jpeg",
  "webp",
] as const;

export const JD_ACCEPT = JD_EXTENSIONS.map((ext) => `.${ext}`).join(",");

export const INLINE_PREVIEW_EXTENSIONS = new Set([
  ".pdf",
  ".txt",
  ".md",
  ".png",
  ".jpg",
  ".jpeg",
  ".webp",
]);

function getLowerExtension(fileName: string): string {
  const dotIdx = fileName.lastIndexOf(".");
  if (dotIdx < 0) return "";
  return fileName.slice(dotIdx).toLowerCase();
}

export function isAllowedJdFileName(name: string): boolean {
  const ext = getLowerExtension(name);
  if (!ext) return false;
  return JD_EXTENSIONS.includes(ext.slice(1) as (typeof JD_EXTENSIONS)[number]);
}

export function isInlinePreviewable(fileName: string): boolean {
  const ext = getLowerExtension(fileName);
  return INLINE_PREVIEW_EXTENSIONS.has(ext);
}

export async function pickJdPathsTauri(): Promise<string[]> {
  const { open } = await import("@tauri-apps/plugin-dialog");
  const selected = await open({
    title: "Attach Job Description File(s)",
    multiple: true,
    filters: [{ name: "Job Description Files", extensions: [...JD_EXTENSIONS] }],
  });
  if (!selected) return [];
  return Array.isArray(selected) ? selected : [selected];
}
