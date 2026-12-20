import { isTauri, tauriInvoke } from "./api/client.ts";

export interface SaveTextFileOptions {
  contents: string;
  filename: string;
  mimeType: string;
  tauriFilter: { name: string; extensions: string[] };
  pickerType?: { description?: string; accept: Record<string, string[]> };
}

/**
 * Save or download a text file via Tauri's native save dialog, File System Access API
 * (when `pickerType` is provided), or a browser Blob download fallback.
 * Returns `false` if the user cancelled the save dialog, `true` otherwise.
 */
export async function saveTextFile(opts: SaveTextFileOptions): Promise<boolean> {
  if (isTauri) {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const chosenPath = await save({
      defaultPath: opts.filename,
      filters: [opts.tauriFilter],
    });
    if (!chosenPath) return false;
    await tauriInvoke("save_text_file", { path: chosenPath, contents: opts.contents });
    return true;
  }

  const blob = new Blob([opts.contents], { type: opts.mimeType });
  if (opts.pickerType) {
    const picker = (
      window as unknown as {
        showSaveFilePicker?: (pickerOpts?: {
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
          suggestedName: opts.filename,
          types: [opts.pickerType],
        });
        const writable = await handle.createWritable();
        await writable.write(blob);
        await writable.close();
        return true;
      } catch (e) {
        if (e instanceof DOMException && e.name === "AbortError") {
          return false;
        }
      }
    }
  }

  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = opts.filename;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
  return true;
}

/**
 * Open a Blob in a new browser tab (`inline = true`) or trigger a download
 * (`inline = false`), revoking the temporary object URL afterward.
 */
export function openOrDownloadBlob(blob: Blob, fileName: string, inline: boolean): void {
  const url = URL.createObjectURL(blob);
  if (inline) {
    window.open(url, "_blank", "noopener,noreferrer");
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
    return;
  }
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}
