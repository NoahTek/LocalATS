# LocalATS Audit — Remaining Open Items

Updated at `v0.3.4-alpha.1` (`dev`, `ce60637`). Previously tracked `v0.3.1` items that have been resolved or refactored (monolith splits, CI E2E/audit/Docker checks, `calendar.rs` index usage, WAL error checking, server route `spawn_blocking`/quotas/permits, MCP text caps & truncation notices, Tauri `spawn_blocking` & symlink checks, fallback token re-migration, and shared `fts`/`is_executable_file`/`delete_stored_files_in_dir`/server test helpers) have been pruned. This file is intentionally **untracked** in git.

---

## Remaining High-Severity Items

- **Unpaginated push sync (`collect_dirty_changes(None)`)** (`src-tauri/src/sync/worker.rs:790`, `crates/core/src/db/sync/push.rs:29`)
  - Loads all `sync_seq = 0` rows into RAM before chunking; the `limit: Option<usize>` parameter exists on `collect_dirty_changes` but is unused by the worker.
- **Natural-key UUIDv7 cross-device sync reconciliation** (`crates/core/src/db/sync/conflicts.rs`, `crates/core/src/db/tags_sources.rs`, `crates/core/src/db/candidates/profiles.rs`)
  - *Mitigated:* `existing_updated_at` is populated on conflict and `candidate_profiles.tags` ↔ `candidate_tags` stay in sync on writes.
  - *Still open:* no automatic cross-table FK-remapping / merge-alias protocol when two offline devices create the same tag, source, or candidate email with different UUIDv7 PKs.

---

## Remaining Medium-Severity Items

- **`src-tauri/src/sync/worker.rs:269-272`** — brittle string-matching for HTTP/network errors (`"401 unauthorized"`, `"403 forbidden"`, `"(401"`, `"(403"`) instead of typed status/error variants.
- **`crates/core/src/db/migrate_v5.rs:424-430`** — orphan child rows dropped during v5 migration are logged via `eprintln!` only (mitigated on disk by `.v4.bak`).
- **`crates/core/src/db/mod.rs:44,115`** — single `Arc<Mutex<Connection>>` reader connection (minor contention only under heavy concurrent HTTP reads).
- **`crates/core/src/services/resume/ingest/commit.rs:286-303,527`** — client-supplied `raw_text` is size-capped but not re-extracted/verified; `normalize_doc_to_docx_path` still writes to a non-dotfile `docx_target`.
- **`crates/core/src/services/resume/extract/doc_convert.rs:541-601`** — Windows PowerShell helper still uses `-ExecutionPolicy Bypass` and runtime `Add-Type` (smart-quote escaping is now fixed).
- **`crates/core/src/services/storage/gc.rs:45,327`** — `gc_expired_tombstone_blobs` / `delete_orphaned_storage_files` have not been re-audited line-by-line for lock/TOCTOU races.
- **`src-tauri/src/sync/config.rs:359-366`** — Windows plaintext fallback token file inherits app-data dir ACLs instead of an explicit owner-only DACL (keychain re-migration on recovery is implemented).
- **`ui/src/lib/store/jobs.ts:339-380`** — simple note mutation actions (`addJobNote`, `updateJobNote`, `deleteJobNote`) lack request-generation/closed-tab checks before refreshing notes.
- **`crates/server/src/main.rs:84-90`** — unauthenticated loopback binding behind a Host-rewriting reverse proxy is still permitted by design (explicit startup warning added).

---

## Remaining Minor / Maintainability Items

- **Largest remaining production files** (excluding `#[cfg(test)] mod tests`):
  - `src-tauri/src/sync/worker.rs` (~1,251 LOC)
  - `crates/mcp/src/prompts.rs` (~1,227 LOC)
  - `crates/mcp/src/transport.rs` (~1,212 LOC)
  - `crates/core/src/db/migrate_v5.rs` (~1,156 LOC, historical migration)
  - `src-tauri/src/sync/config.rs` (~1,056 LOC)
- **Small duplication**:
  - `LOCATION_BADGES` defined in `ui/src/components/storage/utils.ts`, `JobInspector.svelte`, and `TalentResumesSection.svelte`.
  - `formatTimestamp` duplicated in `SettingsSyncSection.svelte` and `NotesLog.svelte`.
- **Test organization**:
  - `src-tauri/src/commands/mod.rs` still hosts ~396 lines of inline `#[cfg(test)]` tests.
  - Remaining coverage gaps: full HTTP Streamable MCP session E2E and `run_sync_cycle` / `spawn_sync_worker` end-to-end tests.
