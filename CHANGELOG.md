# Changelog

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
