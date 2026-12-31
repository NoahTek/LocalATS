# LocalATS Audit — Open Items

Updated at `v0.3.4-alpha.3` (`dev`, `1b1a951`). **0 Critical · 0 High.**
All CI-breaking `cargo fmt` drift, all **14 Medium** findings, the **Logging & Error Handling** items (structured `tracing` across `core`/`server`/`src-tauri` + 5 swallowed-error fixes), and all **Architecture & Oversized Files/Functions** items have been resolved. One deferred caveat remains noted below.

This file is intentionally **untracked** in git.

---

## 1. Remaining Partial Caveat (Deferred)

- **`crates/core/src/services/resume/extract/process.rs`** — Added post-`read()` cancellation checks to shared `read_pipe_with_limit`, but on Windows (`#[cfg(not(unix))]`) a silent grandchild holding stdout/stderr open can still block `pipe.read()` until the handle closes. True non-blocking cancellation requires adding `windows-sys` (`PeekNamedPipe` / `CancelIoEx`) and verifying on Windows.

---

## 2. Low / Maintainability & Housekeeping

### Architecture & Oversized Files/Functions
*All items resolved* (split into focused submodules / extracted inline tests and helpers across `core`, `server`, `mcp`, `src-tauri`, and `ui/`).

### Security / FFI / Sync / Server Polish
- **`crates/core/src/services/resume/extract/process.rs:35-44, 250-255, 309-316`** — 3 sound `unsafe` blocks using raw `extern "C"` declarations for `poll`/`kill`/`getpgid` (could use `libc`/`rustix`; `send_sigkill` itself doesn't guard `pid == 0 || pid == -1`).
- **`src-tauri/src/sync/config/permissions.rs:40`** — Windows `current_process_token_user_buf` should check `(required_len as usize) >= std::mem::size_of::<TOKEN_USER>()` before dereferencing `TOKEN_USER`.
- **`src-tauri/src/sync/config/storage.rs:116-140`** — `load_config_json_unlocked` reads `sync_config.json` before calling `tighten_config_permissions(path)`.
- **`src-tauri/src/sync/config/permissions.rs:183` & `storage.rs:103, 139`** — Unix `tighten_config_permissions` uses path-based `fs::set_permissions` after `symlink_metadata` (minor TOCTOU; prefer fd-based).
- **`src-tauri/src/sync/config/mod.rs:64`** — `SyncConfig` derives `Serialize` with `auth_token` (mitigated by `SyncConfigView` and stripping on save) and does not zeroize on drop.
- **`src-tauri/src/sync/client.rs`** — `download_response_bounded` calls `spawn_blocking` once per HTTP chunk (thousands of dispatches for a 25 MiB file).
- **`src-tauri/src/sync/worker/files.rs:72-117` vs. `commands/sync/bulk.rs:342`** — `LocalFileFingerprint` checks only `len` + `modified` (missing Unix `dev`/`ino`).
- **`src-tauri/src/sync/worker/phases.rs:421`** — In `ServerOnly` mode, if `remove_local_file_verified` fails after `mark_file_local_removed`, error text doesn't suggest running a storage audit (unlike `bulk.rs:463`).
- **`src-tauri/src/sync/worker/mod.rs:489`** — `maybe_run_local_tombstone_gc` runs outside `cycle_lock`.
- **`crates/server/src/routes/resumes.rs` & `storage.rs`** — duplicate `content_disposition_for_resume`.
- **`crates/server/src/common/security.rs:139`** — `LOCALATS_TRUST_PROXY` env var read per authenticated request instead of once at startup.
- **`crates/server/src/routes/storage.rs`** — `upload_storage_file` acquires `heavy_work_permit` before `acquire_storage_file_lock` (deadlock-free, slight contention).
- **`crates/server/src/routes/storage.rs:761-764`** — unlinks blobs after `symlink_metadata` without `dev()`/`ino()` re-check (unlike `services/storage/gc.rs:232-233, 544`).
- **`crates/core/src/db/candidates/search.rs`** — no max length/token count cap on `build_fts_query` input.
- **`crates/core/src/db/migrations.rs:13, 29`** — stale comments (`CURRENT_SCHEMA_VERSION` is 7, not 6; still says `(to implement in 1B)`).
- **`crates/mcp/src/transport/rate_limit.rs:177-191` & `mod.rs:130, 142`** — library callers of `build_http_router*` without `ConnectInfo` share `"unknown"` peer bucket (document in rustdoc); don't document panic on empty/whitespace `auth_token`.
- **`crates/mcp/src/transport/mod.rs:45, 162` & `sessions.rs:211-222`** — no general (non-auth) HTTP rate limit; `MAX_ACTIVE_SESSIONS` (128) surfaces as HTTP `500` instead of `503`/`429`.
- **`crates/mcp/src/tools/resumes.rs:86-99`** — `sanitize_ingest_error` echoes non-path error prefixes verbatim before `": "`.
- **`crates/mcp/src/prompts/format.rs:95` & `tools/resumes.rs:114` vs. `resources.rs:111-136`** — `arg_required_id`/`validate_non_empty_id` ask for a "UUID string" but only check non-empty.
- **`crates/mcp/src/prompts/pipeline_digest.rs:59, 114` & `client_shortlist.rs:68-98`** — `upcoming_events`, `board.cards`, and `candidates` are uncapped in prompt responses.

### Frontend & CI Polish
- **`ui/src/lib/utils/markdown.ts:43-65`** — attaches `afterSanitizeAttributes` hook globally on `DOMPurify` singleton; sets `target="_blank" rel="noopener noreferrer"` even when invalid/relative `href` was stripped.
- **`ui/src/lib/utils/cvHighlight.ts:55-65`** — relies on callers passing pre-sanitized HTML as plain `string`.
- **`ui/src/lib/ics.ts:18-21, 64, 116`** — omits trailing `\r\n` and 75-octet folding; local getters for `formatIcsDate`.
- **`ui/src/lib/store/ingest.ts:183-195`** — fallback hidden `<input type="file">` stays in DOM if user cancels picker.
- **`ui/src/lib/store/sync.ts:97-104` / `state.svelte.ts:400`** — `disposeSyncStore()` is unused (harmless for app-lifetime singleton).
- **`ui/src/components/talent/TalentContactCard.svelte:39` & `ClientInspector.svelte:100`** — LinkedIn URL / Client Website render as plain text instead of `isSafeHttpUrl`-guarded `<a>` links.
- **`ui/src/lib/download.ts:29, 67, 78, 109`** — sole `as unknown as` cast (for `showSaveFilePicker`); fixed 1s/60s `revokeObjectURL` delay.
- **`ui/src/lib/store/bulk.ts:154`** — closes tabs one-by-one inside `runInChunks` instead of batching after completion.
- **`ui/src/components/EventInspector.svelte:74, 84` & `SettingsAboutSection.svelte:50, 67`** — inconsistent error formatting vs. `formatError(err)`.
- **`.github/workflows/ci.yml:70`** — `cargo test` omits `--locked`.
- **`.github/workflows/docker.yml:10`** — `packages: write` and `id-token: write` are workflow-level instead of job-level.
- **`.github/workflows/release.yml`** — Linux desktop & MCP builds are skipped on prerelease tags (`!contains(github.ref_name, '-')`).

---

## 3. Test Coverage Gaps

- **Core / Server**:
  - `migrate_v5` rollback on FK violation.
  - Concurrent upload / disk-quota integration tests covering `jobs` attachments and `storage` PUT.
- **MCP**:
  - `DEFAULT_REQUEST_TIMEOUT` returning `408` over HTTP.
  - `LOCALATS_TRUST_PROXY` end-to-end through `security_guard`, and background session eviction.
  - `localats://candidates/{id}/resume` and `localats://resumes/{id}/text` truncation/empty-text errors; `localats://taxonomy/skills` pagination.
  - `HEAVY_WORK_ACQUIRE_TIMEOUT` saturation tests for `ingest_resumes`/`reparse_candidate_resume`/`retag_all_candidates`.
- **Tauri / Sync**:
  - `run_sync_cycle` / `spawn_sync_worker` / `execute_sync_phases` / `run_cancellable` end-to-end async tests under `src-tauri/src/sync/worker/` (currently coupled to `tauri::AppHandle` + keyring).
  - Real `keyring-core` backend integration test.
  - Command-level tests for `save_sync_config` non-loopback HTTP validation, `reparse_staged_resume` staging guard, `save_text_file` sanitization, and `calendar`/`clients`/`jobs`/`candidates`.
  - `sync_integration.rs`: `upload_file`/`download_file` SHA-256 verification and redirect refusal (`Policy::none()`).
- **Frontend (`ui/`)**:
  - Unit tests for `lib/store/tabs.ts` and `lib/store/modals.ts`; concurrent 401 prompt deduplication and retry-401 clearing in `api-auth.test.ts`.
  - Component-level tests for `Select.svelte`, `DateTimePicker.svelte`, `Modal.svelte`, `DataTable.svelte`, `NotesLog.svelte`.
  - Thin E2E specs (`talent-pool.spec.ts`, `calendar.spec.ts`, `auth-command-palette.spec.ts`) and untested flows (`CommandPalette` modal layering/keyboard nav, `TalentCvTab` highlight/edit/re-parse, `JobModal`/`ClientModal` validation & delete, `SettingsSyncSection` conflict resolution, mobile drawer breakpoint).

---

## 4. Accepted / Deferred by Design

- **`crates/core/src/db/migrate_v5/helpers.rs:64`** — orphan child rows dropped during one-time v4→v5 migration are logged via `tracing::warn!` only (protected on disk by `.v4.bak`).
- **`crates/core/src/services/resume/ingest/commit.rs:286-303`** — client-supplied `raw_text` is size-capped but not re-extracted/verified (accepted by design to preserve preview→commit OCR caching).
- **`crates/core/src/services/resume/extract/doc_convert.rs:541-601`** — Windows PowerShell helper uses `-ExecutionPolicy Bypass` and runtime `Add-Type` (deferred unless AppLocker/EDR flags it).
- **`crates/server/src/main.rs:92-102`** — unauthenticated loopback binding behind a Host-rewriting reverse proxy is permitted by design (explicit startup warning added).
- **`crates/core/src/services/storage/gc.rs:282, 555` & `db/storage/gc.rs:24, 28`** — `fs::remove_file` in `run_gc_expired_tombstone_blobs` executes outside a DB write lock (`AND deleted_at < ?2` in `db/storage/gc.rs` protects flags from being cleared on concurrent restore).
- **`ui/src/lib/api/client.ts:9, 20-33, 105`** — web auth token stored in `sessionStorage` as a Bearer token rather than `HttpOnly` cookies (accepted trade-off for a local-first Bearer API shared with desktop/CLI clients).
