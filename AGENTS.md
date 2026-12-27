# AGENTS.md

## Workspace Layout
- **Rust (Cargo workspace)**: `crates/core`, `crates/server` (`localats-server`), `crates/mcp` (`localats-mcp`), and `src-tauri` (see `Cargo.toml`).
- **Frontend (pnpm workspace)**: `ui/` (`localats-ui`), managed via `pnpm-workspace.yaml` and root `package.json`.
- **Test fixtures**: `testdata/` is a symlink to `/home/manu/Projects/ats-ai/testdata` (assumes that sibling directory exists locally).

## Common Commands
- **Frontend check**: `pnpm ui:check`
- **Frontend tests**: `pnpm ui:test` / `pnpm ui:e2e`
- **Frontend dev / build**: `pnpm ui:dev` / `pnpm ui:build`
- **Server dev**: `pnpm server:dev` (`cargo run -p localats-server`)
- **Server release build**: `pnpm server:build` (runs `pnpm ui:build` first, then `cargo build -p localats-server --release`)
- **Tauri dev / build**: `pnpm dev` / `pnpm build`
- **Rust tests**: `cargo test`

## UI Conventions
- Always use `ui/src/components/Select.svelte` instead of native `<select>` elements for dropdowns.
- Always use `ui/src/components/DataTable.svelte` (along with `DataTableCheckbox.svelte` and `dataTableRowClass` from `ui/src/components/dataTable.ts`) for data tables to keep headers, row hover/selection states, and checkboxes consistent.

## Browser Support
- LocalATS runs both inside Tauri (WebView2 / WebKitGTK / WKWebView) and in modern desktop browsers via `localats-server`.
- **Baseline Widely available** features (including ES2023 `toSorted()` and ES2024 `Promise.withResolvers()` per `ui/tsconfig.json` `target: "ESNext"`) are safe to use directly.
- For **Limited / Newly available** features (e.g., native Sanitizer API `setHTML()`, customizable `<select>`, CSS Anchor Positioning), keep existing fallbacks/components (`DOMPurify`, `Select.svelte`, `Modal.svelte`) unless feature-detected with a lightweight fallback (no heavy new polyfills).

## Verification
- Run `cargo test` for Rust changes and `pnpm ui:check` for frontend changes.
- Run `pnpm ui:build` (or build `ui/dist`) before `cargo test --workspace`, because `localats-server` embeds `ui/dist` via `rust-embed`.

## Low Thinking Level Tasks
Use a **low** thinking level (or lightweight subagent) for routine, deterministic tasks in this repo:
- Running checks and builds (`cargo test`, `pnpm ui:check`, `pnpm server:build`, `pnpm build`)
- Git operations (`git status`, `git diff`, `git log`, branch/tag checks)
- Version bumps (`package.json`, `Cargo.toml`, `src-tauri/tauri.conf.json`) and small config/doc updates
- Searching/reading files, `testdata/` fixtures, or symbol lookups

## Releases
- Update `CHANGELOG.md` whenever creating a stable version tag (without a `-` prerelease suffix, e.g., `v0.3.2`, not `v0.3.1-alpha.1`).
