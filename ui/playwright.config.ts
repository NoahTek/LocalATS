import { defineConfig } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const tempDataDir = fs.mkdtempSync(path.join(os.tmpdir(), "localats-e2e-"));
process.on("exit", () => {
  try {
    fs.rmSync(tempDataDir, { recursive: true, force: true });
  } catch {
    // Best-effort cleanup of temp E2E data directory
  }
});

const executablePath = process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH;

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 30_000,
  use: {
    baseURL: "http://127.0.0.1:4173",
    headless: true,
    launchOptions: executablePath ? { executablePath } : undefined,
    trace: "retain-on-failure",
  },
  webServer: {
    command: "cargo run -p localats-server",
    cwd: path.resolve(import.meta.dirname, ".."),
    url: "http://127.0.0.1:4173/api/health",
    reuseExistingServer: false,
    timeout: 90_000,
    env: {
      ...process.env,
      LOCALATS_BIND: "127.0.0.1:4173",
      LOCALATS_DATA_DIR: tempDataDir,
      LOCALATS_SEED: "1",
    },
  },
});
