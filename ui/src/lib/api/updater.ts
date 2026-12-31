import type { Update } from "@tauri-apps/plugin-updater";
import { fetchWithTimeout, isTauri, tauriInvoke } from "./client.ts";
import { isSafeHttpUrl } from "../format.ts";
import type { UpdateCheckResult, UpdateProgress } from "./types.ts";

const RELEASES_PAGE_URL = "https://github.com/NoahTek/LocalATS/releases";
const GITHUB_LATEST_API_URL = "https://api.github.com/repos/NoahTek/LocalATS/releases/latest";

let pendingUpdate: Update | null = null;

function compareSemver(a: string, b: string): number {
  const splitVersion = (raw: string) => {
    const withoutBuild = raw.split("+")[0] ?? "";
    const dashIdx = withoutBuild.indexOf("-");
    const coreStr = dashIdx === -1 ? withoutBuild : withoutBuild.slice(0, dashIdx);
    const preStr = dashIdx === -1 ? "" : withoutBuild.slice(dashIdx + 1);
    const core = coreStr.split(".").map((n) => parseInt(n, 10) || 0);
    const pre = preStr ? preStr.split(".") : [];
    return { core, pre };
  };

  const va = splitVersion(a);
  const vb = splitVersion(b);
  for (let i = 0; i < Math.max(va.core.length, vb.core.length); i++) {
    const diff = (va.core[i] ?? 0) - (vb.core[i] ?? 0);
    if (diff !== 0) return diff;
  }

  if (va.pre.length === 0 && vb.pre.length === 0) return 0;
  if (va.pre.length === 0) return 1;
  if (vb.pre.length === 0) return -1;

  for (let i = 0; i < Math.max(va.pre.length, vb.pre.length); i++) {
    const ia = va.pre[i];
    const ib = vb.pre[i];
    if (ia === undefined) return -1;
    if (ib === undefined) return 1;
    if (ia === ib) continue;
    const na = /^\d+$/.test(ia);
    const nb = /^\d+$/.test(ib);
    if (na && nb) {
      const diff = Number(ia) - Number(ib);
      if (diff !== 0) return diff;
    } else if (na) {
      return -1;
    } else if (nb) {
      return 1;
    } else {
      return ia < ib ? -1 : 1;
    }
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
  const res = await fetchWithTimeout(
    GITHUB_LATEST_API_URL,
    { headers: { Accept: "application/vnd.github+json" } },
    15_000
  );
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
          releaseUrl: `${RELEASES_PAGE_URL}/tag/v${encodeURIComponent(cleanLatest)}`,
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

    const update = pendingUpdate;
    try {
      await update.downloadAndInstall((event) => {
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
    } finally {
      pendingUpdate = null;
    }

    const { relaunch } = await import("@tauri-apps/plugin-process");
    await relaunch();
  },

  relaunchApp: async (): Promise<void> => {
    if (!isTauri) return;
    const { relaunch } = await import("@tauri-apps/plugin-process");
    await relaunch();
  },
};
