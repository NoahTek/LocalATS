# LocalATS Audit — Open Items

Updated at `v0.3.4-alpha.3` (`dev`, `1acd0a3`). **0 Critical · 0 High.**
All CI-breaking `cargo fmt` drift, all **14 Medium** findings, the **Logging & Error Handling** items (structured `tracing` across `core`/`server`/`src-tauri` + 5 swallowed-error fixes), all **Architecture & Oversized Files/Functions** items, and all **Security / FFI / Sync / Server Polish** items have been resolved. One deferred caveat remains noted below.

This file is intentionally **untracked** in git.

---

## 1. Remaining Partial Caveat (Deferred)

- **`crates/core/src/services/resume/extract/process.rs`** — Added post-`read()` cancellation checks to shared `read_pipe_with_limit`, but on Windows (`#[cfg(not(unix))]`) a silent grandchild holding stdout/stderr open can still block `pipe.read()` until the handle closes. True non-blocking cancellation requires adding `windows-sys` (`PeekNamedPipe` / `CancelIoEx`) and verifying on Windows.

---

## 2. Low / Maintainability & Housekeeping

### Architecture & Oversized Files/Functions
*All items resolved* (split into focused submodules / extracted inline tests and helpers across `core`, `server`, `mcp`, `src-tauri`, and `ui/`).

### Security / FFI / Sync / Server Polish
*All items resolved* (switched Unix FFI to `libc` + `send_sigkill` guard, Windows `TOKEN_USER` length check, fd-based `O_NOFOLLOW` permission tightening before read, `SyncConfig` `skip_serializing` + `zeroize` on drop, buffered download writes, Unix `dev`/`ino` checks on sync removal & server delete, storage audit hint on `ServerOnly` removal failure, `cycle_lock` guard on tombstone GC, deduplicated `content_disposition_for_resume`, startup-cached `LOCALATS_TRUST_PROXY`, file lock before heavy permit on upload, FTS query length/token caps, refreshed migration comments, MCP rustdoc + general request rate limit + `503`/`429` session capacity pre-check, `sanitize_ingest_error` prefix hardening, shared canonical UUID validation, and prompt output caps).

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
