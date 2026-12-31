# LocalATS Audit — Open Items

Updated at `v0.3.4-alpha.2` (`dev`, `b57a551`) following a full cold codebase audit (~97.8K LOC across `crates/core`, `crates/server`, `crates/mcp`, `src-tauri`, `ui/`, Docker, and GitHub Actions). **0 Critical · 0 High.** Overall rating: **8.3 / 10**.

This file is intentionally **untracked** in git.

---

## 1. Medium — Real Bugs, Security & Reliability

### Backend (`crates/core` & `crates/server`)
- **`crates/core/src/db/candidates/search.rs:92-117` & `crates/core/src/services/resume/mod.rs:142-157`** — `build_fts_query()` matches exact `AND|OR|NOT|NEAR` before splitting on `/`, `.`, `,`, and `normalize_for_search()` does not lowercase. Queries like `java/AND`, `foo.OR`, or `a,NOT,b` emit `AND*`/`OR*`/`NOT*`, causing SQLite `fts5: syntax error near "*"` (HTTP 500). Fix by lowercasing after exact operator matching (or quoting keywords) and adding regression tests.
- **`crates/core/src/db/mod.rs:94-99` (plus lines 81, 103, 110, 138, 147, 227, 235)** — `ReadPool::acquire()` panics if opening an additional reader connection fails, and mutex-poison `.expect()` calls can cascade. Return `Result` instead.
- **`crates/server/src/routes/jobs.rs:272-292` & `crates/server/src/routes/resumes.rs:341-355, 366-378, 451-458`** — Partial failure inconsistency: hashing or `mark_file_server_stored()` failing after DB commit returns HTTP 500 while leaving committed rows/blobs marked `has_remote = 0`.
- **`crates/server/src/routes/storage.rs:544-547`, `crates/server/src/routes/resumes.rs:359-363, 389-394`, `crates/server/src/routes/jobs.rs:186-263`** — Concurrent uploads stream 25–100 MiB to disk before acquiring `heavy_work_permit`; `ingest` and `job_attachments` lack `preview`'s 512 MiB staging quota.
- **`crates/core/src/services/resume/extract/process.rs:116-159`** — `#[cfg(not(unix))]` pipe reader calls blocking `pipe.read(...)` instead of polling, so on Windows a silent grandchild holding stdout/stderr leaks a reader thread until process exit.

### MCP (`crates/mcp`)
- **`crates/mcp/src/tools/resumes.rs:226, 278, 529`, `crates/mcp/src/tools/taxonomy.rs:249`, `crates/mcp/src/transport.rs:56, 1181-1186`** — `_permit` from `acquire_heavy_work_permit()` is held in the async handler future rather than moved into `run_blocking`. On 60s HTTP timeout or client disconnect, the permit releases early while blocking OCR/ZIP/DB work keeps running.
- **`crates/mcp/src/transport.rs:32, 35, 564, 637, 765` vs. `crates/mcp/src/tools/mod.rs:27-29`** — `MAX_STDIO_LINE_BYTES` and `MAX_REQUEST_BODY_BYTES` (4 MiB) block `commit_ingest_resumes`'s documented 16–18 MiB batch limit (`MAX_TOOL_ARGS_BYTES`). Align the limits or docs.

### Tauri Desktop & Sync (`src-tauri`)
- **`src-tauri/src/sync/config.rs:843-848` & `761-775`** — `store_token_with_writer` ignores `remove_file_if_exists(fallback_path)` errors after a successful keyring write. Because `load_token_with_io` reads `fallback_path` first, a leftover stale file can silently shadow and overwrite the new keyring token on next load.
- **`src-tauri/src/sync/config.rs:595-605` & `504-513`** — On Windows, `write_file_atomic` only warns via `eprintln!` and still writes the plaintext fallback token when `apply_owner_only_dacl(&file)` fails (fail-open).
- **`src-tauri/src/sync/config.rs:341-357` vs. `src-tauri/src/sync/client.rs:157-179`** — `validate_sync_config_inputs` allows persisting non-loopback plain `http://` URLs that `SyncClient::new` rejects unless `LOCALATS_ALLOW_INSECURE_HTTP=1`. Both validators also accept embedded userinfo, query strings, and fragments.
- **`src-tauri/src/commands/sync/bulk.rs:638` & `src-tauri/src/sync/client.rs:392-415`** — `run_bulk_remove_remote` passes `force = true` even though it already verified `meta.has_local` and sends `X-LocalATS-Local-Sha256`, unnecessarily bypassing server-side last-copy protection.

### Frontend (`ui/`)
- **`ui/src/components/OverviewView.svelte:121-148`** — Broad `$effect` reads `clients`, `jobs`, `boardCards`, `talentPool`, `allJobsCache`, and `jobBoardsCache`, triggering un-debounced `getOverviewData()` + `queryTalentPool(..., 1000)` refetches on unrelated updates; `.catch(() => null)` swallows errors.
- **`ui/src/components/CommandPalette.svelte:80-112, 255, 307-326`** — Duplicates `Modal.svelte`'s stack/focus-trap logic; `Ctrl+K` opens at `z-50` behind higher-z modals (`AuthTokenModal` `z-[70]`, `IngestCvPreviewModal` `z-[55]`) and hijacks `Escape`. Focus restoration doesn't run in `$effect` cleanup when closed externally; line 255 lacks `getClientRects().length > 0` fallback.
- **`ui/src/lib/api/client.ts:62, 108` & `ui/src/lib/api/resumes.ts:28, 92`** — Uniform 30s `DEFAULT_FETCH_TIMEOUT_MS` applies to `/api/resumes/preview` and `/api/resumes/reparse`, which can abort slow multi-page OCR or large ZIP uploads.

---

## 2. Low / Maintainability & Housekeeping

### Logging & Error Handling
- **No structured logging in `crates/core` / `crates/server`** — 45 `eprintln!`/`println!` calls in production (`migrate_v5.rs`, `server/src/main.rs`, `server/src/common.rs`, `db/sync/conflicts.rs:628`, `extract/doc_convert.rs:117`, `extract/ocr.rs:105,130`, `routes/{jobs,resumes,storage}.rs`). `crates/mcp` already uses `tracing`.
- **Swallowed errors**:
  - `crates/server/src/lib.rs:235-239` — `promote_after_mutation` discards `promote_unsequenced_changes()` errors with `let _ =`.
  - `crates/server/src/main.rs:148` — Periodic cleanup/GC `spawn_blocking(...).await` result discarded with `let _ =`.
  - `crates/core/src/services/job_attachments.rs:161` — `clear_rolled_back_attachment_local_flags` ignores `conn.execute(...)` error.
  - `crates/core/src/services/resume/ingest/reparse.rs:104` — `list_skill_aliases().unwrap_or_default()` silently skips aliases on DB failure.
  - `src-tauri/src/commands/updater.rs:57-59` — `.await.ok().flatten()` silently degrades on `JoinError`.

### Architecture & Oversized Files/Functions
- **`crates/server/src/common.rs`** (1,324 lines; ~860 prod) — mixes pagination, rate limiting, `ApiError`/redaction, `TempDirGuard`, `spawn_blocking`, file streaming, Host/Origin checks, and middleware.
- **`crates/core/src/services/storage/mod.rs`** (1,040 lines) & **`gc.rs`** (662 lines) — place `impl Database` SQL methods under `services/` instead of `db/`.
- **Largest production files/functions**: `migrate_v5.rs:163` (`migrate_to_v5`, 994 lines), `src-tauri/src/sync/worker.rs`, `crates/mcp/src/prompts.rs`, `crates/mcp/src/transport.rs`, `src-tauri/src/sync/config.rs`, `db/sync/pull.rs:179` (`apply_sync_pull`, 485 lines), `db/sync/push.rs:269` (`apply_sync_push`, 377 lines).
- **Largest UI components**: `CalendarEventModal.svelte` (653), `SettingsSyncSection.svelte` (612), `JobModal.svelte` (608), `CommandPalette.svelte` (596), `InspectorPanel.svelte` (537).
- **Inline test placement**: `src-tauri/src/commands/mod.rs` hosts ~396 lines of inline `#[cfg(test)]` tests.

### Security / FFI / Sync / Server Polish
- **`crates/core/src/services/resume/extract/process.rs:35-44, 250-255, 309-316`** — 3 sound `unsafe` blocks using raw `extern "C"` declarations for `poll`/`kill`/`getpgid` (could use `libc`/`rustix`; `send_sigkill` itself doesn't guard `pid == 0 || pid == -1`).
- **`src-tauri/src/sync/config.rs:436`** — Windows `current_process_token_user_buf` should check `(required_len as usize) >= std::mem::size_of::<TOKEN_USER>()` before dereferencing `TOKEN_USER`.
- **`src-tauri/src/sync/config.rs:981-985`** — `load_config_json_unlocked` reads `sync_config.json` before calling `tighten_config_permissions(path)`.
- **`src-tauri/src/sync/config.rs:538-560, 647-651`** — Unix `tighten_config_permissions` uses path-based `fs::set_permissions` after `symlink_metadata` (minor TOCTOU; prefer fd-based).
- **`src-tauri/src/sync/config.rs:51`** — `SyncConfig` derives `Serialize` with `auth_token` (mitigated by `SyncConfigView` and stripping on save) and does not zeroize on drop.
- **`src-tauri/src/sync/client.rs:654-662`** — `download_response_bounded` calls `spawn_blocking` once per HTTP chunk (thousands of dispatches for a 25 MiB file).
- **`src-tauri/src/sync/worker.rs:389-426` vs. `commands/sync/bulk.rs:342`** — `LocalFileFingerprint` checks only `len` + `modified` (missing Unix `dev`/`ino`).
- **`src-tauri/src/sync/worker.rs:1174-1190`** — In `ServerOnly` mode, if `remove_local_file_verified` fails after `mark_file_local_removed`, error text doesn't suggest running a storage audit (unlike `bulk.rs:463`).
- **`src-tauri/src/sync/worker.rs:1203`** — `maybe_run_local_tombstone_gc` runs outside `cycle_lock`.
- **`crates/server/src/routes/resumes.rs:464-480` & `storage.rs:102-119`** — duplicate `content_disposition_for_resume`.
- **`crates/server/src/common.rs:791-795`** — `LOCALATS_TRUST_PROXY` env var read per authenticated request instead of once at startup.
- **`crates/server/src/routes/storage.rs:547-563`** — `upload_storage_file` acquires `heavy_work_permit` before `acquire_storage_file_lock`.
- **`crates/server/src/routes/storage.rs:761-764`** — unlinks blobs after `symlink_metadata` without `dev()`/`ino()` re-check (unlike `gc.rs:265-282`).
- **`crates/core/src/db/candidates/search.rs:21-297`** — no max length/token count cap on `build_fts_query` input.
- **`crates/core/src/db/migrations.rs:13, 29`** — stale comments (`CURRENT_SCHEMA_VERSION` is 7, not 6; still says `(to implement in 1B)`).
- **`crates/mcp/src/transport.rs:1044-1057`** — library callers of `build_http_router*` without `ConnectInfo` share `"unknown"` peer bucket (document in rustdoc); `:670, 743` don't document panic on empty/whitespace `auth_token`.
- **`crates/mcp/src/transport.rs:60, 1147-1171, 1735`** — no general (non-auth) HTTP rate limit; `MAX_ACTIVE_SESSIONS` (128) surfaces as HTTP `500` instead of `503`/`429`.
- **`crates/mcp/src/tools/resumes.rs:86-99`** — `sanitize_ingest_error` echoes non-path error prefixes verbatim before `": "`.
- **`crates/mcp/src/prompts.rs:157` & `tools/resumes.rs:114` vs. `resources.rs:111-136`** — `arg_required_id`/`validate_non_empty_id` ask for a "UUID string" but only check non-empty.
- **`crates/mcp/src/prompts.rs:486, 977, 1134`** — `upcoming_events`, `board.cards`, and `candidates` are uncapped in prompt responses.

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
  - `build_fts_query` tests for punctuated uppercase operators (`java/AND`, `foo.OR`, `a,NOT,b`).
  - `ReadPool::acquire` error handling and `migrate_v5` rollback on FK violation.
  - Concurrent upload / disk-quota tests covering `jobs` attachments and `storage` PUT.
- **MCP**:
  - `DEFAULT_REQUEST_TIMEOUT` returning `408` (and verifying heavy-work semaphore behavior on timeout).
  - `LOCALATS_TRUST_PROXY` end-to-end through `security_guard`, and background session eviction.
  - `localats://candidates/{id}/resume` and `localats://resumes/{id}/text` truncation/empty-text errors; `localats://taxonomy/skills` pagination.
  - `HEAVY_WORK_ACQUIRE_TIMEOUT` saturation tests for `ingest_resumes`/`reparse_candidate_resume`/`retag_all_candidates`.
- **Tauri / Sync**:
  - `run_sync_cycle` / `spawn_sync_worker` / `execute_sync_phases` / `run_cancellable` end-to-end async tests (currently coupled to `tauri::AppHandle` + keyring).
  - `fallback_path` removal failure after successful keyring write; real `keyring-core` backend integration test.
  - Command-level tests for `save_sync_config` non-loopback HTTP validation, `reparse_staged_resume` staging guard, `save_text_file` sanitization, and `calendar`/`clients`/`jobs`/`candidates`.
  - `sync_integration.rs`: `upload_file`/`download_file` SHA-256 verification and redirect refusal (`Policy::none()`).
- **Frontend (`ui/`)**:
  - Unit tests for `tabs.ts` and `modals.ts`; concurrent 401 prompt deduplication and retry-401 clearing in `api-auth.test.ts`.
  - Component-level tests for `Select.svelte`, `DateTimePicker.svelte`, `Modal.svelte`, `DataTable.svelte`, `NotesLog.svelte`.
  - Thin E2E specs (`talent-pool.spec.ts`, `calendar.spec.ts`, `auth-command-palette.spec.ts`) and untested flows (`CommandPalette` modal layering/keyboard nav, `TalentCvTab` highlight/edit/re-parse, `JobModal`/`ClientModal` validation & delete, `SettingsSyncSection` conflict resolution, mobile drawer breakpoint).

---

## 4. Accepted / Deferred by Design

- **`crates/core/src/db/migrate_v5.rs:424-430`** — orphan child rows dropped during one-time v4→v5 migration are logged via `eprintln!` only (protected on disk by `.v4.bak`).
- **`crates/core/src/services/resume/ingest/commit.rs:286-303`** — client-supplied `raw_text` is size-capped but not re-extracted/verified (accepted by design to preserve preview→commit OCR caching).
- **`crates/core/src/services/resume/extract/doc_convert.rs:541-601`** — Windows PowerShell helper uses `-ExecutionPolicy Bypass` and runtime `Add-Type` (deferred unless AppLocker/EDR flags it).
- **`crates/server/src/main.rs:84-90`** — unauthenticated loopback binding behind a Host-rewriting reverse proxy is permitted by design (explicit startup warning added).
- **`crates/core/src/services/storage/gc.rs`** — `fs::remove_file` in `gc_expired_tombstone_blobs` executes outside a DB write lock (`AND deleted_at < ?2` protects flags from being cleared on concurrent restore).
- **`ui/src/lib/api/client.ts:9, 20-33, 105`** — web auth token stored in `sessionStorage` as a Bearer token rather than `HttpOnly` cookies (accepted trade-off for a local-first Bearer API shared with desktop/CLI clients).
