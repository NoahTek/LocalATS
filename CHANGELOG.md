# Changelog

## LocalATS v0.3.4 (since v0.3.3)

### ✨ Highlights
- **Sync Conflict Resolution, Push Pagination & DB Read Pool** — Added sync conflict resolution, paginated push support, and a DB read pool (`51e793b`), migrating `db` callers to `try_read_conn` / `try_write_conn` (`f28869b`).
- **Windows Fallback Token DACL** — Applied an owner-only DACL to the Windows fallback sync token file (`8eea59c`, `7e5f33a`, `24293d2`).
- **Keyring v4 & Major Dependency Upgrades** — Migrated from `keyring` v3 to `keyring-core` (`3100220`), upgraded `rusqlite` from `0.33` to `0.44` (`b434156`), and upgraded `zip` from v2 to v9 (`8695b46`).

### 🛡️ Reliability, Security & Hardening
- Resolved high/medium security, FFI, sync, server, MCP, Tauri, and UI audit findings (`e9e350f`, `95fff3d`, `00864df`, `393a7ac`, `52f6ba5`).
- Hardened resume staging, storage GC snapshots, and MCP HTTP E2E tests (`b57a551`).
- Preserved term case when escaping punctuated FTS5 keywords (`0ff4d13`).
- Fixed Windows/non-Apple Unix `cfg` gating for `KEYRING_CONNECT_TIMEOUT_SECS` and `std::io::Read` (`a1988d4`, `1acd0a3`).
- Removed unused re-exports in `server/common/mod.rs` (`5ae073a`).

### 🎨 UI & Accessibility
- Resolved accessibility, keyboard navigation, touch support, focus outline, `rem` font sizing, markdown sanitization, `color-scheme` meta, `autocomplete`, and `aria-labelledby` modal findings (`8790339`, `e044130`, `d770cc9`, `e1cfa01`).
- Refined inspector footer layout, release notes rendering, and always-visible inspector tab close button without hover media gating (`996018c`, `8b014fd`).
- Hardened UI bulk actions, calendar handling, and tag filters (`09b6513`).

### 🧹 Refactoring, Tests & Docs
- Split oversized modules and UI components (`dd43d52`).
- Adopted `tracing` and surfaced swallowed errors (`1b1a951`).
- Expanded core, server, MCP, Tauri, and UI test coverage (`08be9a0`, `75d4740`).
- Updated audit documentation and MCP transport limits (`2b532a4`).

### 🚀 CI & Releases
- Added `windows-check` job for `localats-desktop` and `workflow_dispatch` trigger to `ci.yml` (`0cc1072`).
- Pinned Docker GitHub Actions by SHA (`09b6513`).
- Enabled Linux `.deb` and `localats-mcp` builds on prerelease tags in `release.yml` (skipping `.rpm` and `.AppImage`), and added `:alpha`, `:beta`, and `:rc` prerelease channel tags in `docker.yml`.
- Bumped workspace manifests to `0.3.4`.

**Full Changelog**: `v0.3.3...v0.3.4`

## LocalATS v0.3.3 (since v0.3.2)

### 🐛 Fixes
- **Windows Startup Crash Fix** — Opened temporary pre-migration DB backup files with write access before calling `sync_all()` in `migrate_v5.rs`, `migrate_v6.rs`, and `migrate_v7.rs` so Windows `FlushFileBuffers` no longer fails with `ERROR_ACCESS_DENIED` (os error 5) on launch.

### 🛡️ Reliability & Refactoring
- Hardened DB v7 migration, sync, MCP, subprocess, Docker, and UI edge cases (`70be960`, `9e52b43`).
- Split large `db`, `storage`, `mcp`, and `sync` modules for maintainability (`8857299`).
- Adopted ES2023/ES2024 helpers in the UI and documented browser support (`d4424e4`).

### 🚀 CI & Releases
- Parallelized `localats-mcp` and `localats-desktop` release builds into separate jobs followed by `bundle-*` jobs (`release.yml`), and filtered `create-release` artifact downloads to `localats-windows-*` and `localats-linux-*` so intermediate binaries are not uploaded.
- Replaced QEMU `linux/arm64` emulation with a native `ubuntu-latest` + `ubuntu-24.04-arm` matrix and Cosign-signed multi-arch manifest merge (`docker.yml`).
- Added a compiled-dependency pre-build cache layer to `Dockerfile` and a `main`-branch release cache warmer workflow (`cache-release.yml`).
- Bumped workspace manifests to `0.3.3`.

**Full Changelog**: `v0.3.2...v0.3.3`

## LocalATS v0.3.2 (since v0.3.0)

### ✨ Highlights
- **Desktop ↔ Server Sync & Blob Storage** — Added Last-Write-Wins (LWW) database sync with UUIDv7 entity IDs (schema v5/v6 migrations), soft-delete tombstones, conflict quarantine & retry, keyring token storage, background desktop sync worker with graceful shutdown, and scheduled tombstone blob GC.
- **Storage View & Orphan Cleanup** — Added a dedicated Storage view with inventory filtering, remote/local copy management, last-copy deletion guards, and dry-run/delete cleanup for orphaned server files.
- **Docker & GHCR Deployment** — Added Dockerfile, Compose setup, README documentation, and a Docker CI workflow publishing to GHCR on version tags.
- **Command Palette, Calendar & UI Refinements** — Replaced the header with a command palette and sidebar brand, added the **Zenwritten** monochrome theme preset, unified inspector footers/tabs, moved resume ingest progress to the sidebar, and added unscheduled calendar events with a collapsible panel, month drop modal, and event note previews.
- **Shared `DataTable` Component** — Extracted `DataTable.svelte`, `DataTableCheckbox.svelte`, and `dataTable.ts` so Storage and Talent Pool share consistent shaded `bg-crust` headers, hover/selection states, and hover-reveal indeterminate checkboxes (documented in `AGENTS.md`).

### 🛡️ Reliability & Security Hardening
- **Sync & Storage Safety** — Preserved blob metadata flags on sparse sync updates omitting `sha256`, stripped client-supplied storage fields on new/changed rows, prevented symlink-dereferencing deletes in managed storage, and added an upload/backup drop guard (`StorageUploadGuard`) to clean up aborted `.upload-*.tmp` / `.backup-*.tmp` files.
- **Subprocess Safety** — Added bounded stdout/stderr pipe draining so inherited grandchild pipes cannot hang document extraction, and hardened process-group timeout termination.
- **UI & Dev Proxy** — Deferred `URL.revokeObjectURL` in `saveTextFile` for Firefox/Safari downloads, and rewrote loopback `Origin` headers in the Vite dev proxy to work with strict server origin checks.
- **Fixes** — Hardened sync token/file checks, MCP delete copy, agenda notes, unique conflict handling, soft-delete filters, stage editor defaults, and `CalendarEventModal` local value initialization.

### 🧹 Maintenance & CI
- Migrated entity IDs from `i64` to UUIDv7 strings.
- Added `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` to CI, formatted the Rust workspace, and fixed `clippy::needless_bool` in `extract/quality.rs`.
- Restricted the Docker workflow to trigger on `v*` tags and `workflow_dispatch` (preventing duplicate builds on `main` pushes).
- Bumped workspace manifests to `0.3.2`.

**Full Changelog**: `v0.3.0...v0.3.2`
