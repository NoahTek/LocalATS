import type { Update } from "@tauri-apps/plugin-updater";
import { isTauri, tauriInvoke } from "./client.ts";
import { isSafeHttpUrl } from "../format.ts";
import type { UpdateCheckResult, UpdateProgress } from "./types.ts";

const RELEASES_PAGE_URL = "https://github.com/NoahTek/LocalATS/releases";
const GITHUB_LATEST_API_URL = "https://api.github.com/repos/NoahTek/LocalATS/releases/latest";

let pendingUpdate: Update | null = null;

function compareSemver(a: string, b: string): number {
  const pa = a.split(".").map((n) => parseInt(n, 10) || 0);
  const pb = b.split(".").map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

export async function getAppVersion(fallbackVersion: string): Promise<string> {
  if (!isTauri) return fallbackVersion;
  try {
    const { getVersion } = await import("@tauri-apps/api/app");
    return await getVersion();
  } catch {
    return fallbackVersion;
  }
}

async function checkViaGitHubApi(currentVersion: string): Promise<UpdateCheckResult> {
  const res = await fetch(GITHUB_LATEST_API_URL, {
    headers: { Accept: "application/vnd.github+json" },
  });
  if (res.status === 404) {
    return {
      status: "no_releases",
      currentVersion,
      latestVersion: null,
      releaseUrl: RELEASES_PAGE_URL,
      canAutoInstall: false,
      notes: null,
    };
  }
  if (!res.ok) {
    throw new Error(`GitHub API returned ${res.status}`);
  }
  const data = (await res.json()) as {
    tag_name?: string;
    html_url?: string;
  };
  const latestRaw = (data.tag_name ?? "").replace(/^v/i, "").trim();
  const currentClean = currentVersion.replace(/^v/i, "").trim();
  const hasUpdate = latestRaw.length > 0 && compareSemver(latestRaw, currentClean) > 0;
  return {
    status: hasUpdate ? "update_available" : "up_to_date",
    currentVersion: currentClean,
    latestVersion: latestRaw || null,
    releaseUrl: isSafeHttpUrl(data.html_url) ? data.html_url! : RELEASES_PAGE_URL,
    canAutoInstall: false,
    notes: null,
  };
}

export const updaterApi = {
  getAppVersion,

  checkForUpdates: async (fallbackVersion: string): Promise<UpdateCheckResult> => {
    const currentVersion = await getAppVersion(fallbackVersion);

    if (!isTauri) {
      pendingUpdate = null;
      return checkViaGitHubApi(currentVersion);
    }

    try {
      const target = await tauriInvoke<string | null>("get_updater_target");
      const { check } = await import("@tauri-apps/plugin-updater");
      const update = await check(target ? { target } : undefined);

      if (update) {
        pendingUpdate = update;
        const cleanLatest = update.version.replace(/^v/i, "").trim();
        return {
          status: "update_available",
          currentVersion: update.currentVersion.replace(/^v/i, "").trim(),
          latestVersion: cleanLatest,
          releaseUrl: `${RELEASES_PAGE_URL}/tag/v${cleanLatest}`,
          canAutoInstall: true,
          notes: update.body ?? null,
        };
      }

      pendingUpdate = null;
      return {
        status: "up_to_date",
        currentVersion: currentVersion.replace(/^v/i, "").trim(),
        latestVersion: null,
        releaseUrl: RELEASES_PAGE_URL,
        canAutoInstall: true,
        notes: null,
      };
    } catch (err) {
      pendingUpdate = null;
      const msg = err instanceof Error ? err.message : String(err);
      if (msg.includes("404") || msg.toLowerCase().includes("release json")) {
        return checkViaGitHubApi(currentVersion);
      }
      throw err;
    }
  },

  installUpdate: async (onProgress?: (progress: UpdateProgress) => void): Promise<void> => {
    if (!isTauri || !pendingUpdate) {
      throw new Error("No pending update available to install.");
    }

    let downloadedBytes = 0;
    let totalBytes: number | null = null;

    await pendingUpdate.downloadAndInstall((event) => {
      if (event.event === "Started") {
        totalBytes = event.data.contentLength ?? null;
        downloadedBytes = 0;
        onProgress?.({ phase: "downloading", downloadedBytes, totalBytes });
      } else if (event.event === "Progress") {
        downloadedBytes += event.data.chunkLength;
        onProgress?.({ phase: "downloading", downloadedBytes, totalBytes });
      } else if (event.event === "Finished") {
        onProgress?.({ phase: "installing", downloadedBytes, totalBytes });
      }
    });

    const { relaunch } = await import("@tauri-apps/plugin-process");
    await relaunch();
  },

  relaunchApp: async (): Promise<void> => {
    if (!isTauri) return;
    const { relaunch } = await import("@tauri-apps/plugin-process");
    await relaunch();
  },
};
