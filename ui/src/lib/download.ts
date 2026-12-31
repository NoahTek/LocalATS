import { isTauri, tauriInvoke } from "./api/client.ts";

const DOWNLOAD_OBJECT_URL_REVOKE_MS = 1_000;
const INLINE_OBJECT_URL_REVOKE_MS = 60_000;

interface SaveFilePickerOptions {
  suggestedName?: string;
  types?: { description?: string; accept: Record<string, string[]> }[];
}

interface SaveFileWritable {
  write: (data: Blob) => Promise<void>;
  close: () => Promise<void>;
}

interface SaveFileHandle {
  createWritable: () => Promise<SaveFileWritable>;
}

declare global {
  interface Window {
    showSaveFilePicker?: (options?: SaveFilePickerOptions) => Promise<SaveFileHandle>;
  }
}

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
    return tauriInvoke<boolean>("save_text_file", {
      contents: opts.contents,
      filename: opts.filename,
      filterName: opts.tauriFilter.name,
      filterExtensions: opts.tauriFilter.extensions,
    });
  }

  const blob = new Blob([opts.contents], { type: opts.mimeType });
  if (opts.pickerType && typeof window.showSaveFilePicker === "function") {
    try {
      const handle = await window.showSaveFilePicker({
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

  triggerBlobDownload(URL.createObjectURL(blob), opts.filename);
  return true;
}

function triggerBlobDownload(url: string, fileName: string): void {
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), DOWNLOAD_OBJECT_URL_REVOKE_MS);
}

/**
 * Fetch a Blob and open it in a new tab (`inline = true`) or trigger a download
 * (`inline = false`). When `inline` is `true`, synchronously pre-opens the tab
 * before awaiting `fetchBlob` so popup blockers allow navigation after the async fetch.
 */
export async function fetchAndOpenOrDownload(
  fetchBlob: () => Promise<Blob>,
  fileName: string,
  inline: boolean,
): Promise<void> {
  let pendingTab: Window | null = null;
  if (inline && typeof window !== "undefined") {
    pendingTab = window.open("", "_blank");
    if (pendingTab) pendingTab.opener = null;
  }

  let blob: Blob;
  try {
    blob = await fetchBlob();
  } catch (err) {
    if (pendingTab && !pendingTab.closed) pendingTab.close();
    throw err;
  }

  const url = URL.createObjectURL(blob);
  if (inline) {
    if (pendingTab && !pendingTab.closed) {
      pendingTab.location.href = url;
      setTimeout(() => URL.revokeObjectURL(url), INLINE_OBJECT_URL_REVOKE_MS);
      return;
    }
    triggerBlobDownload(url, fileName);
    return;
  }
  triggerBlobDownload(url, fileName);
}
