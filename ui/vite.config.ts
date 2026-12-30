import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const rootPkg = JSON.parse(
  readFileSync(resolve(import.meta.dirname, "../package.json"), "utf-8")
) as { version: string };

const apiProxyTarget =
  process.env.VITE_API_PROXY_TARGET || "http://127.0.0.1:3000";
const apiProxyOrigin = new URL(apiProxyTarget).origin;
const loopbackHosts = new Set(["localhost", "127.0.0.1", "[::1]"]);

function isLoopbackOrigin(origin: string): boolean {
  try {
    const url = new URL(origin);
    return (
      (url.protocol === "http:" || url.protocol === "https:") &&
      loopbackHosts.has(url.hostname.toLowerCase())
    );
  } catch {
    return false;
  }
}

export default defineConfig({
  define: {
    __APP_VERSION__: JSON.stringify(rootPkg.version),
  },
  plugins: [tailwindcss(), svelte()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      "/api": {
        target: apiProxyTarget,
        changeOrigin: true,
        configure: (proxy) => {
          // Match the rewritten Host header so the server's strict loopback Origin check
          // accepts proxied dev requests from localhost:5173 -> 127.0.0.1:3000.
          proxy.on("proxyReq", (proxyReq, req) => {
            const origin = req.headers.origin;
            if (typeof origin === "string" && isLoopbackOrigin(origin)) {
              proxyReq.setHeader("origin", apiProxyOrigin);
            }
          });
        },
      },
    },
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
});
