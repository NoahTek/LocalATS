# LocalATS Audit — Open Items

Updated at `v0.3.4-alpha.3` (`dev`, `52f6ba5`). **0 Critical · 0 High.**
All CI-breaking `cargo fmt` drift, all **14 Medium** findings, the **Logging & Error Handling** items (structured `tracing` across `core`/`server`/`src-tauri` + 5 swallowed-error fixes), all **Architecture & Oversized Files/Functions** items, all **Security / FFI / Sync / Server Polish** items, and most **Frontend & CI Polish** items (2 remaining below) have been resolved. One deferred caveat remains noted below.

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
*Most items resolved* (scoped `DOMPurify` hook + gated `target`/`rel` on valid links, branded `SanitizedHtml` for `cvHighlight`, RFC 5545 75-octet UTF-8 folding + trailing `\r\n` + UTC all-day dates in `ics.ts`, `cancel` event cleanup on fallback file input in `ingest.ts`, `isSafeHttpUrl`-guarded `<a>` links in `TalentContactCard` & `ClientInspector`, removed `as unknown as` cast & deduplicated blob download in `download.ts`, batched `closeCandidateTab` in `bulk.ts`, unified `formatError(err)` in `EventInspector` & `SettingsAboutSection`, added `--locked` to `cargo test` in `ci.yml`, and moved `packages: write` / `id-token: write` to job level in `docker.yml`).
- **`ui/src/lib/store/sync.ts:97-104` / `state.svelte.ts:400`** — `disposeSyncStore()` is unused (harmless for app-lifetime singleton; kept for lifecycle/test symmetry).
- **`.github/workflows/release.yml`** — Linux desktop & MCP builds are skipped on prerelease tags (`!contains(github.ref_name, '-')`). (Left unchanged pending policy decision.)

---

## 3. Test Coverage Gaps

- **Core / Server**:
  - *Resolved:* `migrate_v5` rollback on FK violation (`test_migrate_v5_rolls_back_on_foreign_key_violation`), concurrent `jobs` attachment upload + file-count staging quota `507` (`test_job_attachment_concurrent_uploads_succeed`, `test_job_attachment_staging_file_quota_returns_507`), and concurrent/oversized `storage` PUT (`test_storage_put_concurrent_same_file_is_atomic_and_leaves_no_tmp`, `test_storage_put_exceeding_max_size_returns_413_and_preserves_existing_blob`).
  - *Deferred:* 512 MiB byte-quota staging limit (`MAX_STAGING_TOTAL_BYTES`) — skipped to avoid writing >512 MiB on disk during tests (file-count quota exercises the same `check_staging_quota_with_limits` paths).
- **MCP**:
  - *Resolved:* `DEFAULT_REQUEST_TIMEOUT` `408` over HTTP (exempting `GET`), `trust_proxy` end-to-end through `security_guard`, background session eviction, `localats://candidates/{id}/resume` & `localats://resumes/{id}/text` empty-text/truncation errors, `localats://taxonomy/skills` pagination, and `HEAVY_WORK_ACQUIRE_TIMEOUT` saturation tests for `ingest_resumes`/`reparse_candidate_resume`/`retag_all_candidates`.
- **Tauri / Sync**:
  - *Resolved:* `sync_integration.rs` `upload_file`/`download_file` SHA-256 verification and `Policy::none()` redirect refusal; pure command guard unit tests for `save_sync_config` non-loopback HTTP/interval/token modes, `reparse_staged_resume` staging dir guard, `save_text_file` filename sanitization, and candidate search/pool limit clamping.
  - *Deferred:* `run_sync_cycle` / `spawn_sync_worker` / `execute_sync_phases` / `run_cancellable` end-to-end async tests under `src-tauri/src/sync/worker/` (requires decoupling from `tauri::AppHandle` + keyring).
  - *Deferred:* Real `keyring-core` backend integration test (OS secret-service dependent; flaky in headless CI).
  - *Note:* `calendar`/`clients`/`jobs`/remaining `candidates` Tauri commands are thin `run_db` passthroughs requiring a live `AppHandle`; their logic is covered in `crates/core` tests.
- **Frontend (`ui/`)**:
  - *Resolved:* Unit tests for `lib/store/tabs.ts` (`store-tabs.test.ts`), `lib/store/modals.ts` (`store-modals.test.ts`), and retry-401 clearing in `api-auth.test.ts`. Expanded Playwright E2E specs (`talent-pool.spec.ts`, `calendar.spec.ts`, `auth-command-palette.spec.ts`) and added `talent-cv.spec.ts` + `modals-and-mobile.spec.ts` covering `CommandPalette` keyboard nav/layering, `TalentCvTab` highlight/edit/re-parse, `JobModal`/`ClientModal` validation & job delete, and mobile drawer breakpoint.
  - *Deferred:* Isolated Svelte component unit tests for `Select.svelte`, `DateTimePicker.svelte`, `Modal.svelte`, `DataTable.svelte`, `NotesLog.svelte` (no Vitest/`@testing-library/svelte` installed; exercised via Playwright E2E instead).
  - *Deferred:* `SettingsSyncSection` conflict resolution E2E (requires heavy sync backend mocking not present in `ui/e2e/`).

---

## 4. Accepted / Deferred by Design

- **`crates/core/src/db/migrate_v5/helpers.rs:64`** — orphan child rows dropped during one-time v4→v5 migration are logged via `tracing::warn!` only (protected on disk by `.v4.bak`).
- **`crates/core/src/services/resume/ingest/commit.rs:286-303`** — client-supplied `raw_text` is size-capped but not re-extracted/verified (accepted by design to preserve preview→commit OCR caching).
- **`crates/core/src/services/resume/extract/doc_convert.rs:541-601`** — Windows PowerShell helper uses `-ExecutionPolicy Bypass` and runtime `Add-Type` (deferred unless AppLocker/EDR flags it).
- **`crates/server/src/main.rs:92-102`** — unauthenticated loopback binding behind a Host-rewriting reverse proxy is permitted by design (explicit startup warning added).
- **`crates/core/src/services/storage/gc.rs:282, 555` & `db/storage/gc.rs:24, 28`** — `fs::remove_file` in `run_gc_expired_tombstone_blobs` executes outside a DB write lock (`AND deleted_at < ?2` in `db/storage/gc.rs` protects flags from being cleared on concurrent restore).
- **`ui/src/lib/api/client.ts:9, 20-33, 105`** — web auth token stored in `sessionStorage` as a Bearer token rather than `HttpOnly` cookies (accepted trade-off for a local-first Bearer API shared with desktop/CLI clients).
