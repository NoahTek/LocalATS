# LocalATS Audit — Remaining Open Items

Updated at `v0.3.4-alpha.1` (`dev`, `ce60637` + local follow-up edits). Previously resolved items—including Windows fallback token file owner-only DACL + `windows-check` CI (PR #8), unified UUIDv7 sync conflict resolution (`resolve_sync_conflict` + `lookup_natural_key_conflict_updated_at` for `job_applications`/`pipeline_stages` + Settings UI actions), push sync pagination (`collect_dirty_changes_page`), typed `SyncClientError` classification, SQLite bounded reader pool, UI `LOCATION_BADGES` / `formatTimestamp` deduplication, `jobs.ts` note race guard tests, monolith splits, CI E2E/audit/Docker checks, `calendar.rs` index usage, WAL error checking, server route `spawn_blocking`/quotas/permits, MCP text caps & truncation notices, Tauri `spawn_blocking` & symlink checks, fallback token re-migration, and shared `fts`/`is_executable_file`/`delete_stored_files_in_dir`/server test helpers—have been pruned. This file is intentionally **untracked** in git.

---

## Remaining Medium / Minor Items

- **`crates/core/src/db/migrate_v5.rs:424-430`** — orphan child rows dropped during v5 migration are logged via `eprintln!` only (mitigated on disk by `.v4.bak`).
- **`crates/core/src/services/resume/ingest/commit.rs:286-303,527`** — client-supplied `raw_text` is size-capped but not re-extracted/verified; `normalize_doc_to_docx_path` still writes to a non-dotfile `docx_target`.
- **`crates/core/src/services/resume/extract/doc_convert.rs:541-601`** — Windows PowerShell helper still uses `-ExecutionPolicy Bypass` and runtime `Add-Type` (smart-quote escaping is fixed).
- **`crates/core/src/services/storage/gc.rs:45,327`** — `gc_expired_tombstone_blobs` / `delete_orphaned_storage_files` have not been re-audited line-by-line for lock/TOCTOU races.
- **`crates/server/src/main.rs:84-90`** — unauthenticated loopback binding behind a Host-rewriting reverse proxy is still permitted by design (explicit startup warning added).
- **Largest remaining production files** (excluding `#[cfg(test)] mod tests`): `src-tauri/src/sync/worker.rs`, `crates/mcp/src/prompts.rs`, `crates/mcp/src/transport.rs`, `crates/core/src/db/migrate_v5.rs`, `src-tauri/src/sync/config.rs`.
- **Test organization**: `src-tauri/src/commands/mod.rs` still hosts ~396 lines of inline `#[cfg(test)]` tests; full HTTP Streamable MCP session E2E and `run_sync_cycle` / `spawn_sync_worker` end-to-end tests remain open.
