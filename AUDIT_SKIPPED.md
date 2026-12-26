# LocalATS Audit — Skipped & Deferred Items

This file tracks all findings from the v0.3.1 codebase audit that were **skipped or deferred** (not yet fixed in the main audit-fix batches). It is intentionally **untracked** in git.

> **In progress in another thread:** The 7 "Worth Doing Soon" items (sparse sync `sha256` wipe, symlink-dereferencing `delete_stored_*_files`, subprocess pipe-hang timeout, upload `.tmp`/`.backup` drop guard, deferred `saveTextFile` `URL.revokeObjectURL`, Vite dev proxy loopback `Origin`, and `cargo fmt` / CI checks) are being handled separately.

---

## Remaining Partial High-Severity Items

- **Natural-key UUIDv7 cross-device sync reconciliation** (`crates/core/src/db/tags_sources.rs`, `crates/core/src/db/candidates/profiles.rs`, `crates/core/src/db/sync.rs`)
  - Creating the same tag, source, or candidate email on two unsynced devices assigns different UUIDv7 PKs, quarantining the losing row (`sync_seq = -1`) and dependent rows.
  - *Already mitigated:* email normalization on sync push and `existing_updated_at` populated on conflict.
  - *Skipped:* full automatic cross-table FK-remapping / merge-alias protocol and syncing `candidate_profiles.tags` ↔ `candidate_tags`.
- **`collect_dirty_changes(None)` push pagination** (`crates/core/src/db/sync.rs`, `src-tauri/src/sync/worker.rs:633`)
  - Loads all `sync_seq = 0` rows across all 16 tables into RAM once before chunking with `split_push_batches`.
  - *Skipped:* requires worker-side push pagination before adding a hard cap.
- **Far-future `updated_at` clock-skew bound in `compare_lww`** (`crates/core/src/db/sync.rs`)
  - Malformed/unparseable timestamps are now rejected in favor of valid RFC 3339 timestamps, but there is no upper-bound clock-skew check against far-future valid timestamps.

---

## Skipped Medium-Severity Items

### `crates/core/src/db/` & `models/`
- **`move_candidate_stage` dirtying untouched siblings** (`crates/core/src/db/candidates/applications.rs:277`) — reordering one card updates `updated_at` and `sync_seq = 0` on every card in the column, resetting `days_in_stage` and increasing sync conflict surface.
- **`retag_all_candidates` lost-update race** (`crates/core/src/db/mod.rs:956`) — reads under read lock, drops lock to compute diffs, then writes without checking prior `updated_at`.
- **`migrate_v5` silently drops orphan child rows** (`crates/core/src/db/migrate_v5.rs:391`) — logs to stderr only while bumping `user_version = 5` (mitigated on disk by `.v4.bak`).
- **Missing cross-entity FK ownership validation** (`crates/core/src/db/notes.rs:11`, `crates/core/src/db/calendar.rs:103`) — doesn't verify `job_application_id` belongs to `candidate_profile_id`/`job_id`, or `job_id` belongs to `client_id`.
- **Silent `PRAGMA journal_mode = WAL` failure & single reader mutex** (`crates/core/src/db/mod.rs:328,493`).
- **`datetime(e.starts_at)` defeats `idx_calendar_events_starts_at`** (`crates/core/src/db/calendar.rs:140`) — intentionally kept until RFC 3339 timezone offsets are normalized on sync push.

### `crates/core/src/services/`
- **Missing size caps / symlink checks / atomic dotfile staging** in some ingestion, OCR, and conversion paths (`commit.rs:288,485,523`, `staging.rs:90`, `doc_convert.rs:84`, `ocr.rs:163`, `extract/mod.rs:181`).
- **Subprocess hardening gaps** (`extract/doc_convert.rs:366,426`, `extract/pdf.rs:51`, `extract/process.rs:119`):
  - Inherited parent env vars (`LD_PRELOAD`, `LD_LIBRARY_PATH`, `UNO_PATH`) when running LibreOffice.
  - No hardened `registrymodifications.xcu` to explicitly disable LibreOffice macros/external links.
  - Windows `ps_single_quote` escapes ASCII `'` only (not Unicode smart quotes); `-ExecutionPolicy Bypass` + runtime `Add-Type`.
  - Bare `"pdftotext"` / `"kill"` instead of `find_cli_binary` / `libc::kill`.
- **TOCTOU & concurrency races** in `gc_expired_tombstone_blobs`, `delete_orphaned_storage_files`, and `job_attachments.rs:219` (DB row inserted before `rename`).
- **Unverified client-supplied `raw_text` & swallowed `parse_method` errors** on commit/ingest (`commit.rs:130,266,520`).
- **Rollback tombstones** in `attach_job_files_from_paths` (`job_attachments.rs:118`) — leaves tombstones with `has_local = 1` after hard-deleting files.

### `crates/server/`
- **Reverse-proxy loopback footgun** (`main.rs:17`) — binding `127.0.0.1:3000` behind a proxy that rewrites `Host` without setting `LOCALATS_TOKEN` exposes data unauthenticated.
- **Synchronous FS I/O on 2-thread Tokio runtime** (`jobs.rs:173`, `resumes.rs:153`, `storage.rs:398`) — `create_dir_all` / `.exists()` called on async worker threads.
- **Unbounded multipart file count, preview staging retention (~2h, no disk quota), missing `upload_storage_file` concurrency permit, and unbounded list endpoints** (`jobs.rs:168`, `resumes.rs:150`, `storage.rs:390`, `candidates.rs:119`).
- **Skipped `Host` validation on SPA static routes** (`lib.rs:132`).

### `crates/mcp/`
- **Cross-port / cross-host `Origin` accepted** when `effective_allowed_hosts` is non-empty (`transport.rs:667`).
- **Unfenced secondary ATS fields in prompt templates** (`prompts.rs:450,472,631,1038`) — `experiences_json`, `educations_json`, `cv_snippet`, notes, and `search_query` interpolated raw (indirect prompt injection surface).
- **Silent 12k char truncation on resume text resources** (`resources.rs:442`) and **unbounded nested/overview/prompt payloads** (`tools/jobs.rs:15`).
- **Missing `raw_text` size cap in `commit_ingest_resumes`** (`tools/resumes.rs:183`) and free-text inputs over `stdio`.
- **Canonical path & raw `anyhow` error leakage** in resume ingestion error strings (`tools/resumes.rs:112,163`).
- **Stale `docs/mcp-design.md`** (`Draft`, integer IDs, old env var names) and minor remaining `docs/mcp-usage.md` tool-mapping details.

### `src-tauri/`
- **Synchronous DB, disk, and OS keyring I/O on Tokio async threads** (`commands/sync.rs:97`, `sync/worker.rs:477,515,525,927,975`).
- **`upload_file` buffers full files into RAM** with `fs::read` (`sync/client.rs:242`) and no 25 MiB / symlink check in bulk/repair paths.
- **Plaintext Windows fallback token file** lacks ACL protection and never re-migrates to OS keychain (`sync/config.rs:337,369`).
- **Inconsistent path/symlink/ID validation** in `run_bulk_remove_local`, `run_bulk_backup`, `repair_temp_path`, and `ensure_local_file_for_open` (`commands/sync.rs:350,550,702`, `commands/mod.rs:146`).
- **Brittle string-matching for HTTP/network errors** (`sync/worker.rs:227`) and unconditional `force = true` on bulk remote delete (`commands/sync.rs:658`).

### `ui/`
- **Stale/closed-tab cache repopulation & missing race guards** in note/attachment/conflict/resume mutations (`lib/store/jobs.ts:320,355`, `clients.ts:109`, `calendar.ts:22`, `sync.ts:116`, `talent.ts:255`).

---

## Skipped Low-Severity Items

- **DB / Models**: `From<&str>` enum coercion silently mapping unknown strings to defaults; `canonical_payload_key` sparse tie-break asymmetry; `candidate_profiles.source_id` missing `ON DELETE SET NULL`; hardcoded `rating = 4` and ms-precision timestamps in `create_candidate_with_resume_tx`; unescaped trigger name interpolation in `migrate_v5.rs:170`; missing `, p.id` tie-breaker in `query_talent_pool_paged`; `delete_job`/`delete_client` vs `delete_job_application` note-prefix inconsistency; unchunked `IN (...)` helpers (`SQLITE_MAX_VARIABLE_NUMBER`); `total_experience_years: Option<f32>` vs SQLite `REAL`.
- **Services**: `map_db_err` top-level downcast only; `update_candidate_resume_text` mapping all DB errors to `Validation`; `update_*` vs `patch_*` empty-string inconsistency; `PatchCalendarEvent` alias; `html_to_markdown` 15 full-string passes & incomplete URL scheme filtering (`data:`, `vbscript:`); DOCX duplicate header/footer extraction & ignored footnotes/endnotes; missing initial SHA-256 on newly attached local files; lossy `u64 as i64` casts; resume parsing edge cases (`parse/name.rs`, `location.rs`, `experience/dates.rs`, `extras.rs`).
- **Server**: write-on-GET in `GET /api/sync/pull` (`routes/sync.rs:28`); inconsistent path redaction in REST responses (`file_path`, `staged_path`); case-sensitive `Bearer ` prefix; `constant_time_eq` minor length-branching note; `upload_storage_file` `starts_with` vs `parent()`; `retag_all_candidates_handler` without heavy-work permit; `POST` returning `200` vs `201`.
- **MCP**: no `is_file()` check in `resolve_allowed_ingest_path`; lazy session eviction & no per-IP session cap (`MAX_ACTIVE_SESSIONS = 128`); `parse_resource_id` not validating UUID format; in-memory `paginate_vec` slicing; `--token` CLI flag visible in process list; `interview_prep_brief` falling back to unrelated `event_id`.
- **Tauri**: `opener:default` broader than needed (`opener:allow-open-url` suffices); cursor reset on `server_url` change even when sync is disabled; non-cancellable shutdown wait on in-flight HTTP calls; `load_config_json_unlocked` missing `is_file()` check; `save_sync_config` missing URL/`sync_interval_secs` validation.
- **UI**: ICS escaping omits bare `\r` and doesn't validate invalid dates (`lib/ics.ts`); web-only API helpers missing `isTauri` guards; inconsistent `encodeURIComponent` on URL path params; hidden `<input type="file">` left on cancel (`ingest.ts:169`); uncleaned `setTimeout` in `NotesLog.svelte:79`; `Modal.svelte:100` missing `isConnected` check; `CommandPalette.svelte` reimplementing modal focus trap; `createJob` redundant board fetches; `bulk.ts` silently skipping IDs outside 200-item loaded pool; `pendingUpdate` not cleared on throw; OCR default inconsistency (`"indra-ocr"` in `BulkIngestReviewModal.svelte` vs `"ocria-nano"` elsewhere); `fontSize` FOUC in `theme-init.js`; minor `Select.svelte` ARIA attributes.

---

## Architecture, Maintainability & Refactoring

- **5 oversized monolith files** (LOC including inline tests):
  - `crates/core/src/db/sync.rs` (3,890+)
  - `crates/core/src/services/storage.rs` (2,850+)
  - `crates/mcp/src/dto.rs` (2,699)
  - `crates/core/src/db/mod.rs` (2,399+)
  - `src-tauri/src/commands/sync.rs` (1,877)
- **Cross-crate duplication**:
  - `validate_file_id`, `MAX_STORAGE_UPLOAD_BYTES`, and `StorageUploadResponse` duplicated between `crates/server` and `src-tauri` (should move to `localats-core`).
  - `delete_stored_job_files` / `delete_stored_resume_files`, `sync_candidate_fts_in_tx` / `sync_candidate_fts_conn`, `is_executable_file`, migration backup helpers, simple note CRUD, `LOCATION_BADGES`, and `formatTimestamp`.
- **DTO & test organization**:
  - `crates/mcp/src/dto.rs` mixes raw `*_json` strings vs untyped `Value` across summary/detail DTOs; `resources.rs` duplicates tool projection logic.
  - `src-tauri/src/commands/mod.rs` hosts 694 lines of tests that mostly test `localats-core`.
  - `crates/server/tests/server_test.rs` and `sync_storage_test.rs` duplicate `setup_test_app`, `EnvVarGuard`, and `DATA_DIR_LOCK`.

---

## CI, Docker & Testing Gaps

- **Unpinned GitHub Actions in `.github/workflows/docker.yml`**:
  - `docker/setup-buildx-action@v3`
  - `docker/login-action@v3`
  - `docker/metadata-action@v5`
  - `docker/build-push-action@v6`
- **Dockerfile**: base images (`rust:1.99-bookworm`, `node:22-bookworm-slim`, `debian:bookworm-slim`) not digest-pinned; `npm install -g pnpm@10` not exact-pinned.
- **CI gaps**: `.github/workflows/ci.yml` does not run `pnpm ui:e2e`, `cargo audit` / `pnpm audit`, or Dockerfile build checks.
- **Notable test gaps**:
  - `crates/core`: `EXPLAIN QUERY PLAN` for calendar query; `reparse_candidate_resume` happy-path & rollback; HTML-to-Markdown adversarial links; `delete_client`/`delete_job` orphan notes; symlink TOCTOU and >25 MiB attachment tests.
  - `crates/server`: `main.rs` env validation; `storage` upload edge cases; `sandbox` CSP check on inline responses; secondary CRUD route coverage.
  - `crates/mcp`: full HTTP Streamable MCP session E2E; exhaustive read-only check across all 46 mutating tools; `commit_ingest_resumes` traversal rejection; prompt-injection fencing tests.
  - `src-tauri`: standalone integration tests; `run_sync_cycle` / `spawn_sync_worker` end-to-end tests.
  - `ui`: unit tests for `cvHighlight.ts`, store mutations, and Svelte components.
