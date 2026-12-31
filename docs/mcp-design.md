# LocalATS MCP Server Design Specification

> **Status:** Implemented (reconciled with `crates/mcp/src/`)  
> **Scope:** Design for `crates/mcp` (`localats-mcp`) exposing LocalATS ATS capabilities over the Model Context Protocol (MCP).

---

## 1. Architecture, Transport & Workspace Layout

### 1.1 Workspace & Crate Layout

The Cargo workspace in [Cargo.toml](../Cargo.toml) defines four members (`crates/core`, `crates/server`, `crates/mcp`, `src-tauri`) with `resolver = "2"`. `crates/mcp` (package name `localats-mcp`) is structured as a **library + binary** crate:

```text
Cargo.toml                  # members = ["crates/core", "crates/server", "crates/mcp", "src-tauri"]
crates/
├── core/                   # localats-core: SQLite WAL DB, models, FTS5, resume parser/OCR, seed
├── server/                 # localats-server: Axum web API + embedded SPA UI
└── mcp/                    # localats-mcp: MCP server (lib + bin)
    ├── Cargo.toml
    └── src/
        ├── lib.rs          # Public MCP server builder, router/service wiring, config
        ├── main.rs         # CLI entrypoint (stdio default + optional HTTP mode)
        ├── state.rs        # McpState (DB handle, read-only flag, ingest roots, heavy-work semaphore)
        ├── dto/            # Decoupled LLM-facing request/response DTOs (serde + schemars) across 10 files
        ├── error.rs        # AtsError / anyhow / JoinError -> MCP error mapping
        ├── server.rs       # Manual rmcp ServerHandler implementation
        ├── resources.rs    # Static (7) and templated (6) localats:// resource handlers
        ├── prompts.rs      # Recruiting workflow prompts (4)
        ├── transport.rs    # Streamable HTTP Host/Origin, Bearer auth, rate limit, timeout & session limits
        └── tools/          # Domain-grouped MCP tool handlers (66 tools across 8 domain modules + mod.rs)
```

#### Crate Dependencies
`crates/mcp/Cargo.toml` depends directly on `localats-core = { path = "../core" }` and contains **zero GUI or Tauri dependencies** (`src-tauri` is never linked).

#### Decision: `crates/mcp` Owns Both `stdio` and Optional Streamable HTTP (with Library Seam for `crates/server`)
- **Primary ownership (`crates/mcp`):** `localats-mcp` owns both the primary `stdio` transport (for local MCP clients) and the optional standalone Streamable HTTP transport (`--transport http --bind 127.0.0.1:<port>`).
- **Relation to `crates/server`:** `crates/server` ([crates/server/src/lib.rs](../crates/server/src/lib.rs)) will **not** mount `/mcp` by default in Phase 1. Keeping `localats-server` focused on `/api/*` + the embedded `ui/dist` SPA avoids pulling `rmcp` and SSE session dependencies into the web UI server binary and keeps startup/CLI flags cleanly separated.
- **Future composability:** Because `crates/mcp` exposes a library (`lib.rs`) with an Axum-compatible Streamable HTTP router builder (e.g., `build_http_router(mcp_state)`), `crates/server` can optionally mount `/mcp` behind `common::security_guard` later via an opt-in Cargo feature (`mcp`) without duplicating any tool or schema code.

---

### 1.2 Rust MCP SDK & Schema Strategy

#### SDK & Crate Selection
Verified against crates.io (`rustc 1.99.1` locally; `rmcp` MSRV is `1.88`):
- **`rmcp = "3.16.0"`** (official Rust MCP SDK) with features:
  - `server` (core server handler & async-rw transport support)
  - `macros` (enabled in `Cargo.toml`, though `crates/mcp/src/` currently registers tools, resources, and prompts manually via `ServerHandler` in `server.rs`, `tool_def::<T>()` + `OnceLock<Vec<Tool>>` + `match` dispatch in `tools/mod.rs`, rather than `#[tool_router]`/`#[tool]`/`#[prompt_router]`/`#[prompt]` macros)
  - `schemars` (JSON Schema generation for tool inputs)
  - `transport-io` (async `stdio` transport)
  - `transport-streamable-http-server` (Streamable HTTP server + SSE session management)
- **`schemars = "1.2.3"`** for `#[derive(schemars::JsonSchema)]` on MCP input/output DTOs.
- **`axum = "0.8"`**, **`tokio = "1"`**, **`clap = "4"`** (with `derive` + `env`), **`tracing = "0.1"`**, and **`tracing-subscriber = "0.3"`** (with `env-filter`).

#### Dedicated DTO Layer (`crates/mcp/src/dto/`)
LLM tool schemas must be **decoupled** from `localats-core` database/domain models (`crates/core/src/models/*`):

1. **No `schemars` pollution in `localats-core`:** `crates/core` models (`Client`, `Job`, `CandidateProfile`, `NewJob`, `UpdateCandidateProfile`, etc.) only derive `serde::{Serialize, Deserialize}` and do not depend on `schemars`. Keeping schema attributes in `crates/mcp/src/dto/*.rs` keeps `localats-core` focused on domain/persistence logic.
2. **LLM-ergonomic input schemas:** Core structs include UI-oriented fields (e.g., `NewJob::save_as_client_default`, `NewJob::save_fee_as_client_default`) or raw storage fields (`file_path`, `raw_text`) that are either unnecessary for tool callers or need different defaults/constraints. DTOs in `dto/*.rs` use `#[schemars(description = "...")]` on every field, explicit enums, bounded pagination (`limit`, `offset`), and required confirmation flags on destructive operations.
3. **Token-efficient output projections:** Models like `CandidateResume` or `CandidateDetails` can contain full extracted `raw_text` payloads. MCP DTO responses can provide compact summaries by default (e.g., `raw_text_preview` / character count, or `include_raw_text: bool` opt-in) so tool outputs do not overwhelm the LLM context window.
4. **Explicit conversions:** `crates/mcp/src/dto/*.rs` implements `From` / `TryFrom` helpers to map validated MCP input DTOs into `localats_core::models::*` and core records into MCP output DTOs.

---

### 1.3 Transport & Stdout Hygiene

#### Primary Transport: `stdio`
- Default mode (`localats-mcp` or `localats-mcp --transport stdio`) serves JSON-RPC 2.0 messages over `stdin` / `stdout` via `BoundedLineReader` (`MAX_STDIO_LINE_BYTES = 4 MiB` per newline-delimited JSON-RPC line).
- Target clients: Claude Desktop, Cursor, T3 Code, and any local MCP host spawning a subprocess.

#### Strict `stdout` Hygiene Rule
In `stdio` mode, **`stdout` is exclusively owned by the MCP JSON-RPC framing layer**. Any non-protocol bytes written to `stdout` (banner text, `println!`, `dbg!`, unredirected logs, or child process output) will corrupt framing and terminate the client session.

Required safeguards:
1. **All tracing/logging to `stderr`:** Initialize `tracing_subscriber::fmt()` with `.with_writer(std::io::stderr)` and `.with_ansi(false)`. Respect `RUST_LOG` (defaulting to `info` or `warn` for noisy dependencies).
2. **Ban `println!` / `print!` in `crates/mcp`:** Enforce `#![deny(clippy::print_stdout)]` (or workspace clippy check) in `crates/mcp/src/lib.rs` and `crates/mcp/src/main.rs`.
3. **Subprocess isolation in `localats-core`:** Verified that `crates/core` library modules do not call `println!` (resume/ingest modules already log to `stderr` via `eprintln!`, and external OCR/PDF subprocesses in `extract/process.rs` and `extract/pdf.rs` capture `Stdio::piped()`). Any new helper or command invoked from `crates/mcp` must likewise capture or redirect `stdout` away from the MCP process `stdout`.

#### Optional Transport: Streamable HTTP
- Invoked with `--transport http --bind 127.0.0.1:3001` (also configurable via `LOCALATS_MCP_TRANSPORT` and `LOCALATS_BIND`, defaulting bind to `127.0.0.1:3001`).
- Serves `rmcp`'s `StreamableHttpService` at `/mcp` (plus `GET /health` returning `{"status":"ok"}`) using Axum with graceful shutdown on `SIGINT`/`SIGTERM` (matching [crates/server/src/main.rs](../crates/server/src/main.rs)).
- **Security model (aligned with [crates/server/src/common.rs](../crates/server/src/common.rs)):**
  - **Loopback enforcement (`loopback_only = addr.ip().is_loopback()`):** When bound to a loopback IP (`127.0.0.1`, `::1`), `security_guard` rejects requests whose `Host` header is not in the allowlist (`localhost`, `127.0.0.1`, `::1` by default, or replaced by `--allowed-hosts <HOSTS>` when provided) with `403 Forbidden` (DNS-rebinding protection), and rejects requests carrying a disallowed `Origin` header with `403 Forbidden` (CSRF protection).
  - **Bearer token auth (`--token` / `LOCALATS_TOKEN`):** When configured, all requests to `/mcp` must present `Authorization: Bearer <token>`, verified using constant-time byte comparison (`401 Unauthorized` with `WWW-Authenticate: Bearer` otherwise). Passing `--token` on the command line logs a warning to `stderr` because `argv` is visible to local users; prefer `LOCALATS_TOKEN`. Empty or whitespace-only tokens fail fast at startup (`serve_http` returns an error; `build_http_router*` panics).
  - **Rate limiting:** General HTTP requests are capped per peer (`REQUEST_RATE_LIMIT_MAX = 300`, `REQUEST_RATE_LIMIT_WINDOW = 60s`), and failed Bearer auth attempts are rate-limited per peer key (`AUTH_RATE_LIMIT_MAX_FAILURES = 10`, `AUTH_RATE_LIMIT_WINDOW = 60s`, `AUTH_RATE_LIMIT_MAX_ENTRIES = 4096`), both returning `429 Too Many Requests` with `Retry-After`.
  - **Reverse proxy peer key (`LOCALATS_TRUST_PROXY`):** Defaults to `false` (uses the TCP socket IP). When set to `1`/`true`/`yes`/`on`, uses the rightmost valid IP in `X-Forwarded-For` (falling back to `X-Real-Ip`, then socket IP) as the peer key for both auth rate limiting and per-IP session capping.
  - **Non-loopback bind policy:** If `--bind` specifies a non-loopback IP without `LOCALATS_TOKEN` / `--token`, startup fails fast unless `--allow-insecure-bind` is explicitly passed (in which case a prominent warning is logged to `stderr`) so an unauthenticated ATS MCP server is never silently exposed on a LAN/WAN interface.
  - **Body, timeout, concurrency & session limits:**
    - `MAX_REQUEST_BODY_BYTES = 4 MiB` (HTTP `/mcp`) and `MAX_STDIO_LINE_BYTES = 4 MiB` (stdio JSON-RPC line).
    - `MAX_ACTIVE_SESSIONS = 128`, `MAX_SESSIONS_PER_IP = 16`, `SESSION_IDLE_TIMEOUT = 300s`, `SESSION_EVICT_INTERVAL = 60s`, and `SESSION_INIT_TIMEOUT = 60s`. Session-less `POST /mcp` requests pre-check capacity and return `503 Service Unavailable` (global cap) or `429 Too Many Requests` (per-IP cap) with `Retry-After: 5`.
    - `DEFAULT_REQUEST_TIMEOUT = 60s` for HTTP `/mcp` requests; `GET /mcp` SSE event streams are explicitly exempt so long-lived streams are not killed.
    - `MAX_CONCURRENT_HEAVY_WORK = 2` (defined in `state.rs`, re-exported by `transport.rs`) with `HEAVY_WORK_ACQUIRE_TIMEOUT = 30s`, scoped specifically to heavy tools (`ingest_resumes`, `preview_ingest_resumes`, `reparse_candidate_resume`, `retag_all_candidates`) rather than all HTTP POSTs.
  - **Tool input size caps (`tools/mod.rs` & `tools/resumes.rs`):** `MAX_TOOL_ARGS_BYTES = 18 MiB` (defense-in-depth cap accommodating a 16 MiB `commit_ingest_resumes` batch plus JSON overhead on stdio), `MAX_INGEST_PATHS = 100`, `MAX_INGEST_PATH_BYTES = 4_096`, `MAX_COMMIT_ITEMS = 200`, `MAX_COMMIT_RAW_TEXT_BYTES = 2 MiB`, and `MAX_COMMIT_BATCH_RAW_TEXT_BYTES = 16 MiB`.
  - **Ingest root policy:** `--ingest-root <PATH>` (`LOCALATS_INGEST_ROOTS`, repeatable or comma-separated) restricts local paths for resume ingestion. It is required unconditionally in `http` mode (which rejects `--allow-any-ingest-root`), and required by default in `stdio` mode unless `--allow-any-ingest-root` is passed.

---

### 1.4 SQLite WAL Concurrency & Lifecycle

`localats-mcp` shares the same SQLite database (`local_ats.db`) as the Tauri desktop app (`src-tauri`) and the browser server (`localats-server`).

#### Database Opening & Path Resolution
- **Default:** `Database::open_default()` resolves `LOCALATS_DATA_DIR` (via `get_app_data_dir()` in [crates/core/src/lib.rs](../crates/core/src/lib.rs)), falling back to the OS local data directory + `LocalATS/local_ats.db`.
- **CLI overrides:**
  - `--data-dir <PATH>`: Sets/overrides the data directory (aligning both `local_ats.db` and resume storage/staging paths under that directory).
  - `--db-path <PATH>`: Opens a specific SQLite file via `Database::open(path)` (useful for testing, staging, or pointing at an isolated DB). Note: if `--db-path` is given without `--data-dir`, resume file operations still use `get_app_data_dir()` unless `--data-dir` is also supplied.

#### WAL Concurrency Characteristics
In [crates/core/src/db/mod.rs](../crates/core/src/db/mod.rs), `Database::open()` configures:
- Separate `writer: Arc<Mutex<Connection>>` and `reader: Arc<Mutex<Connection>>` (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`, `PRAGMA query_only = ON`).
- `PRAGMA journal_mode = WAL`, `PRAGMA foreign_keys = ON`, `PRAGMA synchronous = NORMAL`.
- `busy_timeout(Duration::from_secs(5))` on both connections.

Operational implications when running `localats-mcp` alongside `src-tauri` or `localats-server`:
- **Concurrent reads** across all three processes proceed without blocking writers.
- **Concurrent writes** are serialized across threads within `localats-mcp` via the `writer` mutex and across processes via SQLite file locks + the 5-second `busy_timeout`.
- **Long operations** (e.g., `ingest_resumes` PDF/OCR extraction) should perform CPU-heavy file parsing *before* acquiring the DB write lock (already how `localats-core` stages/parses before DB commit) to keep write lock hold times minimal.

#### Async Offloading (`spawn_blocking`)
Because `Database` wraps `std::sync::Mutex<rusqlite::Connection>` and performs synchronous SQLite/filesystem I/O, **no `Database` or `ats::*` call may execute directly on a Tokio async worker thread**. Mirroring [crates/server/src/common.rs](../crates/server/src/common.rs):

```rust
pub(crate) async fn run_blocking<F, T>(db: &Database, f: F) -> Result<T, McpAppError>
where
    F: FnOnce(Database) -> Result<T, McpAppError> + Send + 'static,
    T: Send + 'static,
{
    let db = db.clone();
    tokio::task::spawn_blocking(move || f(db))
        .await
        .map_err(|e| McpAppError::internal(format!("Blocking task failed: {e}")))?
}
```

#### Startup Maintenance & Seeding Policy
- On startup, `localats-mcp` invokes `localats_core::init_app_runtime(&db, seed_enabled)`:
  - Always prunes stale resume staging directories (`STAGING_DIR_TTL = 1h`).
  - Seeds sample recruiter data (`seed_sample_data_if_empty`) only when **both** `seed_enabled` is `true` **and** `LOCALATS_SEED` allows it (`1`, `true`, `yes`, or unset).
- **CLI flag `--no-seed`:** Passes `seed_enabled = false` to `init_app_runtime(&db, !cli.no_seed)`. This allows automated clients, CI harnesses, and users starting from a blank database to guarantee demo records (`ITC Limited`, `Acme Corp`, sample candidates) are never injected, while preserving parity with `src-tauri` and `localats-server` by default.

---

### 1.5 Safety & Guardrails

#### 1. Read-Only Mode (`--read-only` / `LOCALATS_MCP_READ_ONLY`)
When enabled (`--read-only` or `LOCALATS_MCP_READ_ONLY=1|true|yes`), `localats-mcp` enforces read-only operation at **two** layers:
1. **Tool discovery (`tools/list`):** All write, mutation, ingestion, settings-change, and delete tools are omitted from the advertised tool list so clients do not plan around unavailable actions.
2. **Tool execution (`tools/call`):** Every non-read-only handler verifies `!state.read_only` at entry; if bypassed or invoked directly, it immediately rejects the call with an explicit read-only policy error without touching the database or filesystem.

#### 2. MCP Tool Annotations
Every tool in `crates/mcp` declares accurate MCP `ToolAnnotations` metadata so host UIs (Claude Desktop, Cursor, T3 Code) can apply appropriate approval prompts:
- **`readOnlyHint`**: `true` for all query/list/search/get tools; `false` for all mutations.
- **`destructiveHint`**: `true` for delete/removal tools (`delete_client`, `delete_job`, `delete_candidate`, `delete_job_application`, `delete_candidate_resume`, `delete_*_note`, `delete_source`, `delete_tag`, `delete_calendar_event`, etc.); `false` for additive or non-destructive edits (`create_*`, `update_*`, `add_*_note`, `move_candidate_stage`, `ingest_resumes`).
- **`idempotentHint`**: `true` for state-setting/put-style updates (`update_client`, `update_job`, `update_candidate`, `update_application_status`, `update_application_rating`, `set_ocr_engine`, `retag_all_candidates`); `false` for append/create actions (`create_*`, `add_*_note`, `ingest_resumes`, `submit_candidate_to_job`).
- **`openWorldHint`**: `false` for all tools (operations are strictly scoped to the local SQLite database and local workspace/data files).

#### 3. Explicit `confirm: true` Guardrail for Cascading Deletes
Inspecting [crates/core/src/db/schema.sql](../crates/core/src/db/schema.sql) and `crates/mcp/src/tools/mod.rs`, three top-level soft-deletes (tombstones for sync) trigger broad `ON DELETE CASCADE` deletions:
- `delete_client`: soft-deletes (tombstone for sync) the client and cascades to all `jobs`, `pipeline_stages`, `job_applications`, `client_notes`, `job_notes`, and `calendar_events` for that client.
- `delete_job`: soft-deletes (tombstone for sync) the job and cascades to all `pipeline_stages`, `job_applications`, `job_notes`, and `calendar_events` for that job.
- `delete_candidate`: soft-deletes (tombstone for sync) the candidate and cascades to `job_applications`, `candidate_resumes` (stored resume blobs are removed by deferred GC rather than immediately unlinked from disk), `candidate_notes`, `candidate_tags`, `calendar_events`, and `candidate_search_fts`.

Guardrail rule:
- Input DTOs for `delete_client`, `delete_job`, and `delete_candidate` **must** include `confirm: bool` (or `Option<bool>` defaulting to `false`).
- If `confirm != true`, the tool **must not delete anything** and must return an actionable refusal explaining the cascading impact and instructing the caller to either:
  1. Archive the record instead (via `update_*` with `status: "archived"` where applicable), or
  2. Re-invoke with `confirm: true` only after explicit user confirmation.

#### 4. Consistent `AtsError` → MCP Error Mapping
`crates/core/src/services/ats.rs` defines `AtsError::{NotFound, Validation, Internal}`, while several older `ats::*` and `Database::*` methods currently return `Result<T, String>` or `anyhow::Result<T>`.

`crates/mcp/src/error.rs` will normalize all core/DB errors through a single `McpAppError` type:

| Source Error | Classification | MCP Tool (`tools/call`) Behavior | MCP Protocol / Resource Behavior |
|---|---|---|---|
| `AtsError::NotFound(msg)` (or legacy `"not found"` / `QueryReturnedNoRows`) | Not Found | `CallToolResult::error` (`isError: true`) with clear missing-ID message so the model can re-query | `ErrorData::resource_not_found(msg, None)` (`-32002`) |
| `AtsError::Validation(msg)` (or empty field / invalid enum / SQLite `UNIQUE` or `FOREIGN KEY` constraint / `confirm != true`) | Validation / Invalid Input | `CallToolResult::error` (`isError: true`) with actionable fix guidance | `ErrorData::invalid_params(msg, None)` (`-32602`) |
| Read-only policy violation (`--read-only`) | Policy Refusal | `ErrorData::invalid_request` or `CallToolResult::error` stating server is in read-only mode | `ErrorData::invalid_request` (`-32600`) |
| `AtsError::Internal(msg)` / `JoinError` / unexpected SQLite I/O failure | Internal Error | Log full cause to `stderr`; return sanitized `ErrorData::internal_error` (`-32603`) or `isError: true` without leaking sensitive paths | `ErrorData::internal_error` (`-32603`) |

> **Note:** As part of implementation, legacy `Database::*` / `ats::*` errors mapped via `String` or `anyhow::Error` will pass through a shared classifier (similar to `map_ats_err` in [crates/server/src/common.rs](../crates/server/src/common.rs), expanded to recognize SQLite `UNIQUE` / `FOREIGN KEY` / `CHECK` errors as `Validation` rather than `Internal`).

---

## 2. Tool, Resource & Prompt Surface

### 2.1 Design Conventions & Shared Contracts

All MCP tool, resource, and prompt surfaces follow these cross-cutting rules from Section 1:

1. **Naming & Discovery:** All tool names use `snake_case`. When `--read-only` (or `LOCALATS_MCP_READ_ONLY=1`) is enabled, only tools with `readOnlyHint: true` are registered/advertised in `tools/list`, and all mutating handlers enforce `!state.read_only` at entry.
2. **MCP Annotations:** Every tool sets all four `ToolAnnotations` hints:
   - `readOnlyHint`: `true` for queries, `false` for mutations.
   - `destructiveHint`: `true` for deletes or destructive replacements, `false` for additive/non-destructive updates.
   - `idempotentHint`: `true` for state-setting updates/upserts/deletes where repeated identical calls converge, `false` for append/create/submit actions.
   - `openWorldHint`: `false` across all tools (local SQLite + local filesystem only).
3. **Partial-Update Patch Semantics (`update_client`, `update_job`, `update_candidate`, `update_calendar_event`):**
   - **Omitted field (`undefined`):** Preserves the existing stored value in SQLite.
   - **Explicit `null` on a nullable field:** Clears the column to `NULL` (uses double-option `Option<Option<T>>` with `#[serde(default, deserialize_with = "deserialize_double_option")]` in Rust and nullable schema types via `schemars`).
   - **Explicit `null` on a required/non-null field** (e.g., `client.name`, `job.title`, `candidate.first_name`, `event.title`, `event.starts_at`, `job.status`, `job.employment_type`, `job.currency`, `candidate.source`, `candidate.status`, `client.status`): Rejected with `AtsError::Validation`.
   - **Non-null value:** Trimmed/normalized and applied; empty strings on required text fields (`name`, `title`, `first_name`) are rejected with `AtsError::Validation`.
4. **Cascading Delete Guardrail:** `delete_client`, `delete_job`, and `delete_candidate` require `confirm: true`. Omitting `confirm` or passing `confirm: false` aborts with an actionable refusal describing the cascade scope (`jobs`, `pipeline_stages`, `job_applications`, `candidate_resumes` + disk files, notes, calendar events) and recommending archive (`status: "archived"`) or explicit confirmation.
5. **Context-Window Protection:**
   - List/search endpoints return bounded pages (`limit` + `offset`) and compact summaries—never full `CandidateResume.raw_text` blobs.
   - `get_candidate_details` defaults to `include_resume_text: false`, returning `raw_text_len` and a 300-char `raw_text_preview` per resume. When `include_resume_text: true`, text is capped at `max_resume_chars` (default `4000`, max `50000`) with `raw_text_truncated: bool`. Full or chunked text is available via `get_resume_text` or the `localats://candidates/{candidate_id}/resume` / `localats://resumes/{resume_id}/text` resources.
   - `get_overview` defaults to `include_descriptions: false` so large job descriptions do not bloat workspace snapshots.

---

### 2.2 MCP Tool Catalog (66 Tools, Grouped by Domain)

> **ID Format Note:** All entity identifiers (`client_id`, `job_id`, `candidate_id`, `candidate_profile_id`, `resume_id`, `application_id`, `stage_id`, `target_stage_id`, `move_to_stage_id`, `note_id`, `job_application_id`, `source_id`, `tag_id`, `event_id`) are **UUIDv7 strings** (`string`), not integer IDs. Top-level deletes (`delete_client`, `delete_job`, `delete_candidate`, `delete_candidate_resume`) are soft-deletes (tombstones for sync); stored resume blobs are removed by deferred GC.

#### Domain 1: Discovery & Pipeline

| Tool | Annotations (`R/D/I/O`) | Summary | `localats-core` Mapping |
|---|---|---|---|
| `get_overview` | `true / false / true / false` | Workspace snapshot of jobs and Kanban boards for up to 24 open jobs | `ats::get_overview_data` (+ gap: `ats::get_overview_projection`) |
| `get_job_board` | `true / false / true / false` | Pipeline stages and candidate cards (with pinned/application notes) for one job | `ats::get_job_board` (+ gap: `NotFound` check) |

1. **`get_overview`**
   - **Description:** Return a workspace overview of active/open jobs and their Kanban pipeline boards (up to 24 open jobs).
   - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
   - **Input Schema:**
     - `client_id`: `string | null` (optional UUIDv7 string) — Filter jobs and boards to one client.
     - `include_archived_jobs`: `boolean` (optional, default `false`) — Include archived jobs in the `jobs` list (boards are still built for open jobs only).
     - `include_descriptions`: `boolean` (optional, default `false`) — Include full `Job.description` text.
     - `include_cards`: `boolean` (optional, default `true`) — Include per-stage candidate cards; set `false` for stage counts only.
   - **Output Payload:**
     ```json
     {
       "total_jobs": 12,
       "open_jobs_with_boards": 8,
       "jobs": [{ "id": "01950000-...", "client_id": "01950000-...", "title": "...", "status": "open", "location": "...", "employment_type": "full_time", "salary_min": 1200000, "salary_max": 1800000, "currency": "INR", "fee_percentage": 8.33, "description": null }],
       "boards": {
         "01950000-...": {
           "stages": [{ "id": "01950000-...", "name": "Screening", "position": 1, "stage_type": "screening", "candidate_count": 3 }],
           "cards": [{ "application_id": "01950000-...", "candidate_profile_id": "01950000-...", "full_name": "...", "current_title": "...", "rating": 4, "stage_id": "01950000-...", "stage_position": 0, "days_in_stage": 2, "notes": [] }]
         }
       }
     }
     ```
   - **Core Mapping:** `ats::get_overview_data(&db)` (with DTO projection for `client_id`, `include_descriptions`, and `include_cards`).

2. **`get_job_board`**
   - **Description:** Fetch ordered pipeline stages and Kanban candidate cards (with pinned and application-specific notes) for a job requisition.
   - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
   - **Input Schema:**
     - `job_id`: `string` (**required**, UUIDv7) — Target job ID.
   - **Output Payload:** `{ "job": JobSummary, "stages": PipelineStageSummary[], "cards": CandidateBoardCard[] }`.
   - **Core Mapping:** `ats::get_job_board(&db, job_id)` (Gap 2A: add `db.get_job(job_id)` existence check returning `AtsError::NotFound`).

---

#### Domain 2: Candidates & Resumes

| Tool | Annotations (`R/D/I/O`) | Summary | `localats-core` Mapping |
|---|---|---|---|
| `search_candidates` | `true / false / true / false` | FTS5 boolean search and/or filtered bench listing | `ats::query_talent_pool` (Gap 2A: paged wrapper) |
| `get_candidate_details` | `true / false / true / false` | Full candidate profile, submissions, notes, and resume metadata/previews | `ats::get_candidate_details` |
| `get_resume_text` | `true / false / true / false` | Read full or chunked extracted `raw_text` for a resume | Gap 2A: `ats::get_resume` / `db.get_resume_by_id` |
| `create_candidate` | `false / false / false / false` | Create a candidate profile in the talent pool | Gap 2A: `ats::create_candidate` (`db.create_candidate_profile`) |
| `update_candidate` | `false / false / true / false` | Partial-update (patch) a candidate profile | Gap 2A: `ats::patch_candidate` -> `ats::update_candidate` |
| `delete_candidate` | `false / true / true / false` | Soft-delete candidate profile, applications, notes, and resumes (`confirm: true`) | `ats::delete_candidate` |
| `ingest_resumes` | `false / false / false / false` | Directly parse and ingest local resume files into SQLite + managed storage | `ats::ingest_resumes` |
| `preview_ingest_resumes` | `false / false / false / false` | Stage and parse resume files/ZIPs for duplicate & audit inspection before commit | Gap 2A: `ats::preview_ingest_resumes` (`resume::preview_resume_files`) |
| `commit_ingest_resumes` | `false / false / false / false` | Commit reviewed/staged resume items into SQLite and optionally submit to a job | Gap 2A: `ats::commit_ingest_resumes` (`resume::commit_reviewed_resumes_checked`) |
| `reparse_candidate_resume` | `false / false / true / false` | Re-extract and re-parse a candidate's stored resume with a chosen OCR engine | Gap 2A: `ats::reparse_candidate_resume` (`resume::reparse_candidate_resume`) |
| `update_candidate_resume_text` | `false / false / true / false` | Manually overwrite extracted `raw_text` on a candidate's resume and re-index FTS5 | `ats::update_candidate_resume_text` |
| `delete_candidate_resume` | `false / true / true / false` | Soft-delete a single stored resume record (blob removed by deferred GC) | `ats::delete_candidate_resume` |

3. **`search_candidates`**
   - **Description:** Search the global talent pool using SQLite FTS5 boolean queries (`AND`, `OR`, `NOT`, `-term`, `"phrase"`, normalized tokens like `C++`, `C#`, `.NET`, `Node.js`) or list candidates when `query` is omitted.
   - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
   - **Input Schema:**
     - `query`: `string | null` (optional, default `""`) — FTS5 search query; empty returns active/archived bench sorted by newest.
     - `source`: `string | null` (optional) — Filter by sourcing channel key (e.g. `"linkedin"`, `"naukri"`, `"direct"`).
     - `status`: `"active" | "archived"` (optional, default `"active"`) — Profile status filter.
     - `limit`: `integer` (optional, default `25`, range `1..=200`) — Maximum results to return.
     - `offset`: `integer` (optional, default `0`, min `0`) — Pagination offset.
   - **Output Payload:**
     ```json
     {
       "total_returned": 25,
       "limit": 25,
       "offset": 0,
       "has_more": true,
       "candidates": [
         {
           "id": 42,
           "full_name": "Aarav Mehta",
           "email": "aarav@example.com",
           "phone": "+91-98...",
           "current_title": "Staff Backend Engineer",
           "current_company": "Acme FinTech",
           "location": "Bengaluru",
           "highest_education": "B.Tech in Computer Science",
           "total_experience_years": 8.5,
           "source": "linkedin",
           "tags": "Rust, PostgreSQL, Kubernetes",
           "status": "active",
           "cv_snippet": "...designed [[Rust]] microservices on [[Kubernetes]]...",
           "submission_count": 2
         }
       ]
     }
     ```
     *(Omits raw `educations_json`, `experiences_json`, `notes`, and full resume text to keep search responses compact.)*
   - **Core Mapping:** Gap 2A `ats::query_talent_pool_paged` (wrapping `db.query_talent_pool` with SQL `OFFSET` + `limit + 1` for `has_more`).

4. **`get_candidate_details`**
   - **Description:** Fetch a candidate's full profile (parsed education, experience timeline, certifications, languages, links), job submissions, recruiter notes, and attached resumes.
   - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
   - **Input Schema:**
     - `candidate_id`: `string` (**required**, UUIDv7) — Candidate profile ID.
     - `include_resume_text`: `boolean` (optional, default `false`) — Include extracted `raw_text` on attached resumes (bounded by `max_resume_chars`).
     - `max_resume_chars`: `integer` (optional, default `4000`, range `100..=50000`) — Maximum characters of `raw_text` per resume when `include_resume_text` is `true`.
   - **Output Payload:**
     - `profile`: Full `CandidateProfile` with parsed JSON arrays (`educations`, `experiences`, `additional_links`, `certifications`, `languages`) decoded when valid JSON (fallback to raw string).
     - `submissions`: `SubmissionDetail[]`.
     - `notes`: `CandidateNote[]`.
     - `resumes`: Array of `{ id, candidate_profile_id, file_name, file_size, parse_method, uploaded_at, raw_text_len, raw_text_preview (first 300 chars), raw_text (only when include_resume_text=true), raw_text_truncated (bool) }` *(internal `file_path` omitted or kept diagnostic-free)*.
   - **Core Mapping:** `ats::get_candidate_details(&db, candidate_id)`.

5. **`get_resume_text`**
   - **Description:** Read the extracted `raw_text` of a stored resume in full or paginated character slices without re-fetching the entire candidate dossier.
   - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
   - **Input Schema:**
     - `resume_id`: `string | null` (optional UUIDv7) — Specific resume ID. Either `resume_id` or `candidate_id` must be provided.
     - `candidate_id`: `string | null` (optional UUIDv7) — Fetch the latest resume for this candidate when `resume_id` is omitted.
     - `offset_chars`: `integer` (optional, default `0`, min `0`) — Character offset to start reading from.
     - `max_chars`: `integer` (optional, default `12000`, range `100..=50000`) — Maximum characters to return.
   - **Output Payload:** `{ "resume_id": "01950000-...", "candidate_profile_id": "01950000-...", "file_name": "cv.pdf", "parse_method": "digital", "total_chars": 18420, "offset_chars": 0, "returned_chars": 12000, "has_more": true, "text": "..." }`.
   - **Core Mapping:** Gap 2A `ats::get_resume(&db, resume_id)` / `ats::get_latest_resume(&db, candidate_id)`.

6. **`create_candidate`**
   - **Description:** Create a new candidate profile in the global talent pool (normalizes tags/email and indexes into FTS5).
   - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`.
   - **Input Schema:**
     - `first_name`: `string` (**required**, non-empty after trim)
     - `last_name`: `string` (optional, default `""`)
     - `email`: `string | null` (optional; trimmed & lowercased; unique when non-null)
     - `phone`: `string | null` (optional)
     - `linkedin_url`: `string | null` (optional)
     - `current_company`: `string | null` (optional)
     - `current_title`: `string | null` (optional)
     - `location`: `string | null` (optional)
     - `highest_education`: `string | null` (optional)
     - `total_experience_years`: `number | null` (optional)
     - `educations_json`, `experiences_json`, `additional_links_json`, `certifications_json`, `languages_json`: `string | null` (optional JSON strings)
     - `source`: `string | null` (optional, default `"direct"`)
     - `tags`: `string | null` (optional comma-separated tags; normalized against `candidate_tags`)
     - `notes`: `string | null` (optional profile summary note)
   - **Output Payload:** `CandidateProfile`.
   - **Core Mapping:** Gap 2A `ats::create_candidate(&db, NewCandidateProfile)`.

7. **`update_candidate`**
   - **Description:** Partially update a candidate profile. Only provided fields are modified; pass `null` to clear nullable fields (`email`, `phone`, `tags`, etc.).
   - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
   - **Input Schema:**
     - `candidate_id`: `string` (**required**, UUIDv7)
     - `first_name`: `string` (optional; non-empty if present, `null` rejected)
     - `last_name`: `string` (optional; `null` rejected)
     - `email`, `phone`, `linkedin_url`, `current_company`, `current_title`, `location`, `highest_education`, `educations_json`, `experiences_json`, `additional_links_json`, `certifications_json`, `languages_json`, `tags`, `notes`: `string | null` (optional; omit = keep, `null` = clear)
     - `total_experience_years`: `number | null` (optional; omit = keep, `null` = clear)
     - `source`: `string` (optional; `null`/empty rejected)
     - `status`: `"active" | "archived"` (optional; `null` rejected)
   - **Output Payload:** Updated `CandidateProfile`.
   - **Core Mapping:** Gap 2A `ats::patch_candidate(&db, candidate_id, PatchCandidateProfile)` -> `ats::update_candidate`.

8. **`delete_candidate`**
   - **Description:** Soft-delete (tombstone for sync) a candidate profile and cascade-delete its job applications, notes, tags, calendar events, and resumes (stored resume blobs are removed by deferred GC). Requires `confirm: true`.
   - **Annotations:** `readOnlyHint: false`, `destructiveHint: true`, `idempotentHint: true`, `openWorldHint: false`.
   - **Input Schema:**
     - `candidate_id`: `string` (**required**, UUIDv7)
     - `confirm`: `boolean` (optional, default `false`) — Must be `true` to execute cascading delete.
   - **Output Payload:** `{ "deleted_candidate_id": "01950000-...", "status": "deleted" }`.
   - **Core Mapping:** `ats::delete_candidate(&db, candidate_id)`.

9. **`ingest_resumes`**
   - **Description:** Parse and directly ingest one or more local resume files (`.pdf`, `.docx`, `.doc`, `.rtf`, `.zip`) from disk into the talent pool.
   - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`.
   - **Input Schema:**
     - `paths`: `string[]` (**required**, min 1 item) — Absolute local file paths to ingest.
     - `include_resume_text`: `boolean` (optional, default `false`) — Include truncated `raw_text` (up to `4000` chars) in returned `resume` summaries.
   - **Output Payload:** `{ "ingested_count": 2, "error_count": 0, "ingested": [{ "profile": CandidateProfile, "resume": ResumeSummary }], "errors": string[] }`.
   - **Core Mapping:** `ats::ingest_resumes(&db, &paths)` (Gap 2A: verify non-empty paths & readable files).

10. **`preview_ingest_resumes`**
    - **Description:** Stage and parse local resume files/ZIPs into a temporary staging batch without writing to SQLite, returning extracted metadata, `audit_flags`, duplicate candidate matches, and `staged_path` handles for review before `commit_ingest_resumes`.
    - **Annotations:** `readOnlyHint: false` *(writes staging files)*, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`.
    - **Input Schema:**
      - `paths`: `string[]` (**required**, min 1 item) — Absolute local file paths (`.pdf`, `.docx`, `.doc`, `.rtf`, `.zip`).
      - `include_resume_text`: `boolean` (optional, default `false`) — Include `raw_text` (truncated to `max_resume_chars`, default `4000`).
      - `max_resume_chars`: `integer` (optional, default `4000`, range `100..=50000`).
    - **Output Payload:** `{ "items": ResumePreviewSummary[], "errors": string[] }` (each item includes `id`, `staged_path`, `file_name`, parsed fields, `audit_flags`, `tags`, `raw_text_len`, `parse_method`, `status` [`"ready" | "duplicate" | "missing_email" | "error"`], `duplicate_candidate_id`, `error_message`).
    - **Core Mapping:** Gap 2A `ats::preview_ingest_resumes(&db, &paths)` -> `resume::preview_resume_files`.

11. **`commit_ingest_resumes`**
    - **Description:** Commit reviewed/staged resume items into SQLite and managed storage, optionally updating duplicate profiles and submitting ingested candidates to a job requisition.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`.
    - **Input Schema:**
      - `items`: `CommitResumeItemDto[]` (**required**, min 1 item) — Must include `staged_path` (inside managed staging dir), `file_name`, `first_name`, `last_name`, `update_if_duplicate: bool`, plus optional reviewed fields (`email`, `phone`, `linkedin_url`, `current_title`, `current_company`, `location`, `highest_education`, `educations`, `experiences`, `total_experience_years`, `additional_links`, `certifications`, `languages`, `tags`, `raw_text`, `parse_method`).
      - `source`: `string | null` (optional, default `"bulk_sourcing"`) — Sourcing channel key to record.
      - `job_id`: `string | null` (optional UUIDv7) — Automatically submit each created/updated candidate to this job.
      - `include_resume_text`: `boolean` (optional, default `false`).
    - **Caps:** At most `200` items (`MAX_COMMIT_ITEMS`), `2 MiB` per item `raw_text` (`MAX_COMMIT_RAW_TEXT_BYTES`), and `16 MiB` total `raw_text` across the batch (`MAX_COMMIT_BATCH_RAW_TEXT_BYTES`).
    - **Output Payload:** `{ "created": usize, "updated": usize, "skipped": usize, "submitted": usize, "ingested": [{ "profile": CandidateProfile, "resume": ResumeSummary }], "errors": string[] }`.
    - **Core Mapping:** Gap 2A `ats::commit_ingest_resumes` -> `resume::commit_reviewed_resumes_checked(&db, &items, source, job_id, true)`.

12. **`reparse_candidate_resume`**
    - **Description:** Re-extract text from an already-ingested resume using a specified OCR/extraction engine and fill any missing candidate profile fields and skills.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `candidate_id`: `string` (**required**, UUIDv7)
      - `resume_id`: `string` (**required**, UUIDv7)
      - `ocr_engine`: `"ocria-nano" | "tesseract" | "indra-ocr" | "off"` (optional, default uses configured `resolve_ocr_engine`)
      - `include_resume_text`: `boolean` (optional, default `false`)
    - **Output Payload:** `CandidateDetails` projection (same context-safe resume projection as `get_candidate_details`).
    - **Core Mapping:** Gap 2A `ats::reparse_candidate_resume(&db, candidate_id, resume_id, engine)`.

13. **`update_candidate_resume_text`**
    - **Description:** Manually replace the extracted `raw_text` of a candidate's resume (sets `parse_method = "manual"` and re-indexes FTS5).
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `candidate_id`: `string` (**required**, UUIDv7)
      - `resume_id`: `string` (**required**, UUIDv7)
      - `raw_text`: `string` (**required**)
      - `include_resume_text`: `boolean` (optional, default `false`)
    - **Output Payload:** `CandidateDetails` projection.
    - **Core Mapping:** `ats::update_candidate_resume_text(&db, candidate_id, resume_id, &raw_text)`.

14. **`delete_candidate_resume`**
    - **Description:** Soft-delete (tombstone for sync) a single resume record (its stored blob is removed by deferred GC) and refresh the candidate's FTS5 search index.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: true`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `resume_id`: `string` (**required**, UUIDv7)
    - **Output Payload:** `{ "deleted_resume_id": "01950000-...", "status": "deleted" }`.
    - **Core Mapping:** `ats::delete_candidate_resume(&db, resume_id)`.

---

#### Domain 3: Clients & Jobs

| Tool | Annotations (`R/D/I/O`) | Summary | `localats-core` Mapping |
|---|---|---|---|
| `list_clients` | `true / false / true / false` | List active and/or archived client accounts | Gap 2A: `ats::list_clients` (`db.list_clients` / `list_archived_clients`) |
| `get_client` | `true / false / true / false` | Fetch a single client account (with optional notes & jobs) | Gap 2A: `ats::get_client` (`db.get_client`) |
| `create_client` | `false / false / false / false` | Create a new client account | Gap 2A: `ats::create_client` (`db.create_client`) |
| `update_client` | `false / false / true / false` | Partial-update (patch) a client account or archive/unarchive it | Gap 2A: `ats::patch_client` -> `ats::update_client` |
| `delete_client` | `false / true / true / false` | Cascade-delete client, jobs, stages, applications, notes, and events (`confirm: true`) | `ats::delete_client` |
| `list_jobs` | `true / false / true / false` | List jobs filtered by `client_id` and `status` | Gap 2A: `ats::list_jobs` (`db.list_jobs` / `list_archived_jobs`) |
| `get_job` | `true / false / true / false` | Fetch a single job requisition (with optional notes & stage summary) | Gap 2A: `ats::get_job` (`db.get_job`) |
| `create_job` | `false / false / false / false` | Create a job requisition under a client with default/custom pipeline stages | Gap 2A: `ats::create_job` (`db.create_job`) |
| `update_job` | `false / false / true / false` | Partial-update (patch) a job requisition | Gap 2A: `ats::patch_job` -> `ats::update_job` |
| `delete_job` | `false / true / true / false` | Cascade-delete job, stages, applications, notes, and events (`confirm: true`) | `ats::delete_job` |

15. **`list_clients`**
    - **Description:** List client accounts filtered by status (`active`, `archived`, or `all`).
    - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `status`: `"active" | "archived" | "all"` (optional, default `"active"`)
      - `limit`: `integer` (optional, default `100`, range `1..=500`)
      - `offset`: `integer` (optional, default `0`, min `0`)
    - **Output Payload:** `{ "clients": Client[], "total_returned": usize, "has_more": bool }`.
    - **Core Mapping:** Gap 2A `ats::list_clients(&db, status)`.

16. **`get_client`**
    - **Description:** Fetch a client account by ID, optionally including its notes and job requisitions.
    - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `client_id`: `string` (**required**, UUIDv7)
      - `include_notes`: `boolean` (optional, default `true`)
      - `include_jobs`: `boolean` (optional, default `true`)
    - **Output Payload:** `{ "client": Client, "notes": ClientNote[] | null, "jobs": Job[] | null }`.
    - **Core Mapping:** Gap 2A `ats::get_client(&db, client_id)`.

17. **`create_client`**
    - **Description:** Create a new recruiting client account.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`.
    - **Input Schema:**
      - `name`: `string` (**required**, non-empty after trim)
      - `website`, `contact_name`, `contact_email`, `contact_phone`, `notes`: `string | null` (optional)
      - `fee_percentage`: `number | null` (optional)
    - **Output Payload:** `Client`.
    - **Core Mapping:** Gap 2A `ats::create_client(&db, NewClient)`.

18. **`update_client`**
    - **Description:** Partially update a client account. Omitted fields are preserved; `null` clears nullable fields.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `client_id`: `string` (**required**, UUIDv7)
      - `name`: `string` (optional; non-empty if present, `null` rejected)
      - `website`, `contact_name`, `contact_email`, `contact_phone`, `notes`: `string | null` (optional; omit = keep, `null` = clear)
      - `fee_percentage`: `number | null` (optional; omit = keep, `null` = clear)
      - `status`: `"active" | "archived"` (optional; `null` rejected)
    - **Output Payload:** Updated `Client`.
    - **Core Mapping:** Gap 2A `ats::patch_client(&db, client_id, PatchClient)` -> `ats::update_client`.

19. **`delete_client`**
    - **Description:** Soft-delete (tombstone for sync) a client account and cascade-delete all its jobs, pipeline stages, applications, notes, and calendar events. Requires `confirm: true`.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: true`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `client_id`: `string` (**required**, UUIDv7)
      - `confirm`: `boolean` (optional, default `false`) — Must be `true`.
    - **Output Payload:** `{ "deleted_client_id": "01950000-...", "status": "deleted" }`.
    - **Core Mapping:** `ats::delete_client(&db, client_id)`.

20. **`list_jobs`**
    - **Description:** List job requisitions, optionally filtered by `client_id` and `status`.
    - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `client_id`: `string | null` (optional UUIDv7)
      - `status`: `"non_archived" | "open" | "closed" | "draft" | "archived" | "all"` (optional, default `"non_archived"`)
      - `include_descriptions`: `boolean` (optional, default `false`)
      - `limit`: `integer` (optional, default `100`, range `1..=500`)
      - `offset`: `integer` (optional, default `0`, min `0`)
    - **Output Payload:** `{ "jobs": JobSummary[], "total_returned": usize, "has_more": bool }`.
    - **Core Mapping:** Gap 2A `ats::list_jobs(&db, client_id, status)`.

21. **`get_job`**
    - **Description:** Fetch a single job requisition by ID, optionally including its pipeline stages and job notes.
    - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `job_id`: `string` (**required**, UUIDv7)
      - `include_stages`: `boolean` (optional, default `true`)
      - `include_notes`: `boolean` (optional, default `true`)
    - **Output Payload:** `{ "job": Job, "stages": PipelineStage[] | null, "notes": JobNote[] | null }`.
    - **Core Mapping:** Gap 2A `ats::get_job(&db, job_id)`.

22. **`create_job`**
    - **Description:** Create a new job requisition under a client. Automatically inherits client `fee_percentage` and `default_pipeline_stages` when omitted and provisions `Applied`, middle stages, `Hired`, and `Rejected`.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`.
    - **Input Schema:**
      - `client_id`: `string` (**required**, UUIDv7)
      - `title`: `string` (**required**, non-empty after trim)
      - `department`, `location`, `description`: `string | null` (optional)
      - `employment_type`: `"full_time" | "contract" | "part_time" | "internship"` (optional, default `"full_time"`)
      - `salary_min`, `salary_max`, `fee_percentage`: `number | null` (optional)
      - `currency`: `string | null` (optional, default `"INR"`)
      - `status`: `"open" | "closed" | "draft" | "archived"` (optional, default `"open"`)
      - `pipeline_stages`: `Array<{ name: string, stage_type: "screening" | "interview" | "shortlisted" | "offer" }> | null` (optional custom middle stages)
      - `save_fee_as_client_default`: `boolean` (optional, default `false`)
      - `save_as_client_default`: `boolean` (optional, default `false`)
    - **Output Payload:** `Job` (plus provisioned `stages: PipelineStage[]`).
    - **Core Mapping:** Gap 2A `ats::create_job(&db, NewJob)`.

23. **`update_job`**
    - **Description:** Partially update a job requisition. Omitted fields are preserved; `null` clears nullable fields.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `job_id`: `string` (**required**, UUIDv7)
      - `client_id`: `string` (optional UUIDv7; `null` rejected)
      - `title`: `string` (optional; non-empty if present, `null` rejected)
      - `department`, `location`, `description`: `string | null` (optional; omit = keep, `null` = clear)
      - `employment_type`: `"full_time" | "contract" | "part_time" | "internship"` (optional; `null` rejected)
      - `salary_min`, `salary_max`, `fee_percentage`: `number | null` (optional; omit = keep, `null` = clear)
      - `currency`: `string` (optional; `null`/empty rejected)
      - `status`: `"open" | "closed" | "draft" | "archived"` (optional; `null` rejected)
      - `save_fee_as_client_default`: `boolean` (optional, default `false`)
    - **Output Payload:** Updated `Job`.
    - **Core Mapping:** Gap 2A `ats::patch_job(&db, job_id, PatchJob)` -> `ats::update_job`.

24. **`delete_job`**
    - **Description:** Soft-delete (tombstone for sync) a job requisition and cascade-delete its pipeline stages, job applications, notes, and calendar events. Requires `confirm: true`.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: true`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `job_id`: `string` (**required**, UUIDv7)
      - `confirm`: `boolean` (optional, default `false`) — Must be `true`.
    - **Output Payload:** `{ "deleted_job_id": "01950000-...", "status": "deleted" }`.
    - **Core Mapping:** `ats::delete_job(&db, job_id)`.

---

#### Domain 4: Pipeline & Applications

| Tool | Annotations (`R/D/I/O`) | Summary | `localats-core` Mapping |
|---|---|---|---|
| `update_job_pipeline` | `false / false / true / false` | Replace/reorder middle pipeline stages for a job with candidate migration | Gap 2A: `ats::update_job_pipeline` (`db.update_job_pipeline`) |
| `submit_candidate_to_job` | `false / false / false / false` | Submit a candidate profile to a job requisition | Gap 2A: `ats::submit_candidate_to_job` (`db.submit_candidate_to_job`) |
| `move_candidate_stage` | `false / false / true / false` | Move an application to another stage and position (syncs status) | Gap 2A: `ats::move_candidate_stage` (`db.move_candidate_stage`) |
| `update_application_rating` | `false / false / true / false` | Set or clear the 1–5 star rating on an application | Gap 2A: `ats::update_application_rating` (`db.update_application_rating`) |
| `update_application_status` | `false / false / true / false` | Set application status (`active`, `hired`, `rejected`, `withdrawn`) | Gap 2A: `ats::update_application_status` (`db.update_application_status`) |
| `delete_job_application` | `false / true / true / false` | Remove a candidate submission from a job (preserves notes with prefix) | `ats::delete_job_application` |

25. **`update_job_pipeline`**
    - **Description:** Update a job's middle pipeline stages (between fixed `Applied` and `Hired`/`Rejected` anchors), migrating candidates out of any deleted stages.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `job_id`: `string` (**required**, UUIDv7)
      - `stages`: `Array<{ id: string | null, name: string, stage_type: "screening" | "interview" | "shortlisted" | "offer" }>` (**required**)
      - `delete_stage_migrations`: `Array<{ stage_id: string, move_to_stage_id: string | null }>` (optional, default `[]`) — Target stage for applications on removed stages (defaults to `Applied` stage).
      - `save_as_client_default`: `boolean` (optional, default `false`)
    - **Output Payload:** `{ "job_id": "01950000-...", "stages": PipelineStage[] }`.
    - **Core Mapping:** Gap 2A `ats::update_job_pipeline(&db, job_id, UpdateJobPipeline)`.

26. **`submit_candidate_to_job`**
    - **Description:** Submit an existing candidate profile to a job requisition, placing them in the initial stage (or specified `current_stage_id`).
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`.
    - **Input Schema:**
      - `job_id`: `string` (**required**, UUIDv7)
      - `candidate_profile_id`: `string` (**required**, UUIDv7)
      - `current_stage_id`: `string | null` (optional UUIDv7; defaults to job's lowest-position stage, must belong to `job_id`)
      - `stage_position`: `integer | null` (optional, default `0`)
      - `rating`: `integer | null` (optional, range `1..=5`)
      - `status`: `"active" | "hired" | "rejected" | "withdrawn"` (optional, default `"active"`)
    - **Output Payload:** `JobApplication`.
    - **Core Mapping:** Gap 2A `ats::submit_candidate_to_job(&db, NewJobApplication)`.

27. **`move_candidate_stage`**
    - **Description:** Move a job application to a target stage (and 0-based position within that stage), automatically syncing `status` (`hired` for Hired stage, `rejected` for Rejected stage, `active` otherwise).
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `application_id`: `string` (**required**, UUIDv7)
      - `target_stage_id`: `string` (**required**, UUIDv7; must belong to the application's `job_id`)
      - `new_position`: `integer` (optional, default `0`, min `0`)
    - **Output Payload:** `{ "application_id": "01950000-...", "target_stage_id": "01950000-...", "new_position": 0, "status": "moved" }`.
    - **Core Mapping:** Gap 2A `ats::move_candidate_stage(&db, application_id, target_stage_id, new_position)`.

28. **`update_application_rating`**
    - **Description:** Set (1–5) or clear (`null`) the star rating on a job application.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `application_id`: `string` (**required**, UUIDv7)
      - `rating`: `integer | null` (**required**; `1..=5` or `null` to clear)
    - **Output Payload:** `{ "application_id": "01950000-...", "rating": 5 }`.
    - **Core Mapping:** Gap 2A `ats::update_application_rating(&db, application_id, rating)`.

29. **`update_application_status`**
    - **Description:** Update a job application's status (`active`, `hired`, `rejected`, `withdrawn`). Setting `hired` or `rejected` moves the card to the matching terminal stage; re-activating from a terminal stage moves it back to the first non-terminal stage.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `application_id`: `string` (**required**, UUIDv7)
      - `status`: `"active" | "hired" | "rejected" | "withdrawn"` (**required**)
    - **Output Payload:** `{ "application_id": "01950000-...", "status": "hired" }`.
    - **Core Mapping:** Gap 2A `ats::update_application_status(&db, application_id, &status)`.

30. **`delete_job_application`**
    - **Description:** Delete/undo a candidate's submission to a job. Any candidate notes linked to that submission are preserved and prefixed with `[Deleted submission: <Job> — <Client>]`.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: true`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `application_id`: `string` (**required**, UUIDv7)
    - **Output Payload:** `{ "deleted_application_id": "01950000-...", "status": "deleted" }`.
    - **Core Mapping:** `ats::delete_job_application(&db, application_id)`.

---

#### Domain 5: Notes (Candidate, Client, Job, Calendar Event)

All four note tables support list, add, update, and delete operations (`pinned` notes sort first).

| Tool | Annotations (`R/D/I/O`) | Summary | `localats-core` Mapping |
|---|---|---|---|
| `list_candidate_notes` | `true / false / true / false` | List notes for a candidate | Gap 2A: `ats::list_candidate_notes` (`db.list_notes_for_candidate`) |
| `add_candidate_note` | `false / false / false / false` | Add a note to a candidate (optionally tied to an application) | `ats::add_note` |
| `update_candidate_note` | `false / false / true / false` | Edit content, application link, or pin state of a candidate note | `ats::update_note` |
| `delete_candidate_note` | `false / true / true / false` | Delete a candidate note | Gap 2A: `ats::delete_note` (`db.delete_note`) |
| `list_client_notes` | `true / false / true / false` | List notes for a client account | Gap 2A: `ats::list_client_notes` (`db.list_client_notes`) |
| `add_client_note` | `false / false / false / false` | Add a note to a client account | `ats::add_client_note` |
| `update_client_note` | `false / false / true / false` | Edit content or pin state of a client note | `ats::update_client_note` |
| `delete_client_note` | `false / true / true / false` | Delete a client note | Gap 2A: `ats::delete_client_note` (`db.delete_client_note`) |
| `list_job_notes` | `true / false / true / false` | List notes for a job requisition | Gap 2A: `ats::list_job_notes` (`db.list_job_notes`) |
| `add_job_note` | `false / false / false / false` | Add a note to a job requisition | `ats::add_job_note` |
| `update_job_note` | `false / false / true / false` | Edit content or pin state of a job note | `ats::update_job_note` |
| `delete_job_note` | `false / true / true / false` | Delete a job note | Gap 2A: `ats::delete_job_note` (`db.delete_job_note`) |
| `list_event_notes` | `true / false / true / false` | List notes for a calendar event | Gap 2A: `ats::list_event_notes` (`db.list_event_notes`) |
| `add_event_note` | `false / false / false / false` | Add a note to a calendar event | Gap 2A: `ats::add_event_note` (`db.add_event_note`) |
| `update_event_note` | `false / false / true / false` | Edit content or pin state of a calendar event note | Gap 2A: `ats::update_event_note` (`db.update_event_note`) |
| `delete_event_note` | `false / true / true / false` | Delete a calendar event note | Gap 2A: `ats::delete_event_note` (`db.delete_event_note`) |

31–46. **Notes Input & Output Contracts:**
- **`list_candidate_notes` / `list_client_notes` / `list_job_notes` / `list_event_notes`**
  - Input: `{ candidate_id | client_id | job_id | event_id: string (required, UUIDv7) }`.
  - Output: `{ "notes": CandidateNote[] | ClientNote[] | JobNote[] | EventNote[] }`.
- **`add_candidate_note`**
  - Input: `candidate_id: string` (**required**, UUIDv7), `content: string` (**required**, non-empty), `job_application_id: string | null` (optional UUIDv7), `pinned: boolean` (optional, default `false`).
  - Output: `CandidateNote`.
- **`update_candidate_note`**
  - Input: `note_id: string` (**required**, UUIDv7), `content: string` (**required**, non-empty), `job_application_id: string | null` (optional UUIDv7), `pinned: boolean` (optional, default `false`).
  - Output: `CandidateNote`.
- **`add_client_note` / `add_job_note` / `add_event_note`**
  - Input: `{ client_id | job_id | event_id: string (required, UUIDv7) }`, `content: string` (**required**, non-empty), `pinned: boolean` (optional, default `false`).
  - Output: `ClientNote` / `JobNote` / `EventNote`.
- **`update_client_note` / `update_job_note` / `update_event_note`**
  - Input: `note_id: string` (**required**, UUIDv7), `content: string` (**required**, non-empty), `pinned: boolean` (optional, default `false`).
  - Output: `ClientNote` / `JobNote` / `EventNote`.
- **`delete_candidate_note` / `delete_client_note` / `delete_job_note` / `delete_event_note`**
  - Input: `note_id: string` (**required**, UUIDv7).
  - Output: `{ "deleted_note_id": string, "status": "deleted" }`.

---

#### Domain 6: Taxonomy, Sources, Tags & Skill Aliases

| Tool | Annotations (`R/D/I/O`) | Summary | `localats-core` Mapping |
|---|---|---|---|
| `list_sources` | `true / false / true / false` | List candidate sourcing channels | Gap 2A: `ats::list_sources` (`db.list_candidate_sources`) |
| `create_source` | `false / false / false / false` | Create a custom candidate source | Gap 2A: `ats::create_source` (`db.create_candidate_source`) |
| `update_source` | `false / false / true / false` | Rename a candidate source and propagate key updates | Gap 2A: `ats::update_source` (`db.update_candidate_source`) |
| `delete_source` | `false / true / true / false` | Delete a non-`direct` source (reassigns candidates to `direct`) | Gap 2A: `ats::delete_source` (`db.delete_candidate_source`) |
| `list_tags` | `true / false / true / false` | List normalized tags with candidate counts | Gap 2A: `ats::list_tags` (`db.list_tags`) |
| `create_tag` | `false / false / false / false` | Create a tag in the normalized tag table | Gap 2A: `ats::create_tag` (`db.create_tag`) |
| `update_tag` | `false / false / true / false` | Rename a tag and rebuild candidate CSV + FTS5 | Gap 2A: `ats::update_tag` (`db.update_tag`) |
| `delete_tag` | `false / true / true / false` | Delete a tag and remove it from candidate profiles + FTS5 | Gap 2A: `ats::delete_tag` (`db.delete_tag`) |
| `list_skill_aliases` | `true / false / true / false` | List custom recruiter skill aliases | Gap 2A: `ats::list_skill_aliases` (`db.list_skill_aliases`) |
| `upsert_skill_alias` | `false / false / true / false` | Insert or update a custom skill alias mapping | Gap 2A: `ats::upsert_skill_alias` (`db.upsert_skill_alias`) |
| `delete_skill_alias` | `false / true / true / false` | Delete a custom skill alias by `surface_form` | Gap 2A: `ats::delete_skill_alias` (`db.delete_skill_alias`) |
| `normalize_skills` | `true / false / true / false` | Normalize surface skill names or extract canonical skills from text | Gap 2A: `ats::normalize_skills` (`SkillTaxonomy` + aliases) |
| `retag_all_candidates` | `false / false / true / false` | Re-extract normalized skills and missing title/company across all candidates | Gap 2A: `ats::retag_all_candidates` (`db.retag_all_candidates`) |

47–50. **`list_sources` / `create_source` / `update_source` / `delete_source`**
    - `list_sources`: Input `{}` -> Output `{ "sources": CandidateSource[] }`.
    - `create_source`: Input `{ label: string (required) }` -> Output `CandidateSource`.
    - `update_source`: Input `{ source_id: string (required, UUIDv7), label: string (required) }` -> Output `CandidateSource`.
    - `delete_source`: Input `{ source_id: string (required, UUIDv7) }` -> Output `{ "deleted_source_id": string, "status": "deleted" }` (refuses deleting `"direct"` with `Validation`).

51–54. **`list_tags` / `create_tag` / `update_tag` / `delete_tag`**
    - `list_tags`: Input `{}` -> Output `{ "tags": TagRecord[] }`.
    - `create_tag`: Input `{ name: string (required) }` -> Output `TagRecord`.
    - `update_tag`: Input `{ tag_id: string (required, UUIDv7), name: string (required) }` -> Output `TagRecord`.
    - `delete_tag`: Input `{ tag_id: string (required, UUIDv7) }` -> Output `{ "deleted_tag_id": string, "status": "deleted" }`.

55–57. **`list_skill_aliases` / `upsert_skill_alias` / `delete_skill_alias`**
    - `list_skill_aliases`: Input `{}` -> Output `{ "aliases": CustomSkillAlias[] }`.
    - `upsert_skill_alias`: Input `{ surface_form: string (required), canonical_name: string (required), category: "hard_skill" | "soft_skill" | "certification" | "domain" (optional, default "hard_skill") }` -> Output `CustomSkillAlias`.
    - `delete_skill_alias`: Input `{ surface_form: string (required) }` -> Output `{ "surface_form": string, "deleted": bool }` (returns `NotFound` if absent).

58. **`normalize_skills`**
    - **Description:** Normalize a list of skill tags or extract canonical skills from a job description / resume snippet using the bundled skill taxonomy plus custom recruiter aliases.
    - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `skills`: `string[] | null` (optional) — Surface forms to normalize (e.g. `["k8s", "postgres", "golang"]`).
      - `text`: `string | null` (optional) — Free-form text (e.g. JD or CV excerpt) to extract canonical skills from. At least one of `skills` or `text` must be provided.
    - **Output Payload:** `{ "normalized_skills": string[], "extracted_from_text": string[] }`.
    - **Core Mapping:** Gap 2A `ats::normalize_skills(&db, skills, text)` (uses `SkillTaxonomy::global()` + `db.list_skill_aliases()`).

59. **`retag_all_candidates`**
    - **Description:** Re-run skill extraction and tag normalization across all candidate profiles using the bundled taxonomy and current custom aliases, filling blank title/company without overwriting manual edits, and rebuilding `candidate_tags` and FTS5.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:** `{}` (no arguments).
    - **Output Payload:** `{ "updated": usize }`.
    - **Core Mapping:** Gap 2A `ats::retag_all_candidates(&db)` (`db.retag_all_candidates`).

---

#### Domain 7: Calendar & Settings

| Tool | Annotations (`R/D/I/O`) | Summary | `localats-core` Mapping |
|---|---|---|---|
| `list_calendar_events` | `true / false / true / false` | Filter calendar events by date range, type, status, candidate, job, or client | Gap 2A: `ats::list_calendar_events` (`db.list_calendar_events`) |
| `get_calendar_event` | `true / false / true / false` | Fetch a single calendar event (optionally with its event notes) | Gap 2A: `ats::get_calendar_event` (`db.get_calendar_event`) |
| `create_calendar_event` | `false / false / false / false` | Schedule an interview, follow-up, deadline, or other calendar event | Gap 2A: `ats::create_calendar_event` (`db.create_calendar_event`) |
| `update_calendar_event` | `false / false / true / false` | Partial-update (patch) a calendar event | Gap 2A: `ats::update_calendar_event` (`db.update_calendar_event`) |
| `delete_calendar_event` | `false / true / true / false` | Delete a calendar event and its notes | Gap 2A: `ats::delete_calendar_event` (`db.delete_calendar_event`) |
| `get_ocr_engine` | `true / false / true / false` | Read the active OCR engine setting (`ocria-nano`, `tesseract`, `indra-ocr`, `off`) | `resume::resolve_ocr_engine` |
| `set_ocr_engine` | `false / false / true / false` | Persist the default OCR engine setting | Gap 2A: `ats::set_ocr_engine` (`db.set_setting`) |

60. **`list_calendar_events`**
    - **Description:** List calendar events (interviews, follow-ups, deadlines) matching optional date bounds and entity filters.
    - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `start`: `string | null` (optional RFC 3339 timestamp) — Include events ending/starting on or after `start`.
      - `end`: `string | null` (optional RFC 3339 timestamp) — Include events starting on or before `end`.
      - `event_type`: `"interview" | "follow_up" | "deadline" | "other" | null` (optional)
      - `status`: `"unscheduled" | "scheduled" | "completed" | "cancelled" | null` (optional)
      - `candidate_profile_id`, `job_id`, `client_id`: `string | null` (optional UUIDv7)
      - `limit`: `integer` (optional, default `100`, range `1..=500`)
      - `offset`: `integer` (optional, default `0`, min `0`)
    - **Output Payload:** `{ "events": CalendarEventItem[], "total_returned": usize, "has_more": bool }`.
    - **Core Mapping:** Gap 2A `ats::list_calendar_events(&db, CalendarEventFilter)`.

61. **`get_calendar_event`**
    - **Description:** Fetch a calendar event by ID, optionally including its `event_notes`.
    - **Annotations:** `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `event_id`: `string` (**required**, UUIDv7)
      - `include_notes`: `boolean` (optional, default `true`)
    - **Output Payload:** `{ "event": CalendarEventItem, "notes": EventNote[] | null }`.
    - **Core Mapping:** Gap 2A `ats::get_calendar_event(&db, event_id)`.

62. **`create_calendar_event`**
    - **Description:** Create a new calendar event linked optionally to a candidate, job, application, and/or client.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: false`, `openWorldHint: false`.
    - **Input Schema:**
      - `title`: `string` (**required**, non-empty)
      - `starts_at`: `string` (**required**, RFC 3339 timestamp)
      - `ends_at`: `string | null` (optional RFC 3339 timestamp; must be `>= starts_at`)
      - `event_type`: `"interview" | "follow_up" | "deadline" | "other"` (optional, default `"interview"`)
      - `status`: `"unscheduled" | "scheduled" | "completed" | "cancelled"` (optional, default `"scheduled"`)
      - `all_day`: `boolean` (optional, default `false`)
      - `location`, `description`: `string | null` (optional)
      - `candidate_profile_id`, `job_id`, `job_application_id`, `client_id`: `string | null` (optional UUIDv7)
    - **Output Payload:** `CalendarEventItem`.
    - **Core Mapping:** Gap 2A `ats::create_calendar_event(&db, NewCalendarEvent)`.

63. **`update_calendar_event`**
    - **Description:** Partially update a calendar event. Omitted fields are preserved; `null` clears nullable fields (`ends_at`, `location`, `description`, `candidate_profile_id`, `job_id`, `job_application_id`, `client_id`).
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `event_id`: `string` (**required**, UUIDv7)
      - `title`: `string` (optional; non-empty if present, `null` rejected)
      - `event_type`: `"interview" | "follow_up" | "deadline" | "other"` (optional; `null` rejected)
      - `status`: `"unscheduled" | "scheduled" | "completed" | "cancelled"` (optional; `null` rejected)
      - `starts_at`: `string` (optional RFC 3339; `null` rejected)
      - `all_day`: `boolean` (optional; `null` rejected)
      - `ends_at`, `location`, `description`, `candidate_profile_id`, `job_id`, `job_application_id`, `client_id`: nullable types (optional; omit = keep, `null` = clear)
    - **Output Payload:** Updated `CalendarEventItem`.
    - **Core Mapping:** Gap 2A `ats::update_calendar_event(&db, event_id, UpdateCalendarEvent)` (`db.update_calendar_event`).

64. **`delete_calendar_event`**
    - **Description:** Delete a calendar event and cascade-delete its notes.
    - **Annotations:** `readOnlyHint: false`, `destructiveHint: true`, `idempotentHint: true`, `openWorldHint: false`.
    - **Input Schema:**
      - `event_id`: `string` (**required**, UUIDv7)
    - **Output Payload:** `{ "deleted_event_id": "01950000-...", "status": "deleted" }`.
    - **Core Mapping:** Gap 2A `ats::delete_calendar_event(&db, event_id)`.

65–66. **`get_ocr_engine` & `set_ocr_engine`**
    - **`get_ocr_engine`**: Input `{}` -> Output `{ "engine": "ocria-nano" | "tesseract" | "indra-ocr" | "off" }`. Maps to `resume::resolve_ocr_engine(&db)`.
    - **`set_ocr_engine`**: Input `{ "engine": "ocria-nano" | "tesseract" | "indra-ocr" | "off" (required) }` -> Output `{ "engine": string }`. Maps to Gap 2A `ats::set_ocr_engine(&db, &engine)` (validates enum strictly before `db.set_setting("ocr_engine", ...)`).

---

### 2.3 MCP Resources & Resource Templates

All resources are read-only, available even under `--read-only`, and execute through `run_blocking`. Missing IDs return MCP `ErrorData::resource_not_found` (`-32002`).

#### Static Resources (`resources/list` — 7 resources)

| URI | Name | MIME Type | Description | Backing Query |
|---|---|---|---|---|
| `localats://overview` | `Workspace Overview` | `application/json` | Non-archived jobs and Kanban boards for up to 24 open jobs | `ats::get_overview_data(&db)` |
| `localats://jobs` | `Active Jobs` | `application/json` | Non-archived job requisitions (default page limit `DEFAULT_LIST_LIMIT = 100`) | `ats::list_jobs(&db, None, Some("active"))` |
| `localats://clients` | `Active Clients` | `application/json` | Active client accounts (default page limit `DEFAULT_LIST_LIMIT = 100`) | `ats::list_clients(&db, Some("active"))` |
| `localats://calendar/events` | `Calendar Events` | `application/json` | Scheduled & upcoming calendar events ordered by `starts_at ASC` (default page limit `DEFAULT_LIST_LIMIT = 100`) | `ats::list_calendar_events(&db, &CalendarEventFilter::default())` |
| `localats://taxonomy/skills` | `Skill Taxonomy` | `application/json` | Bundled `SkillTaxonomy::global()` entries + custom `skill_aliases` (each capped at `MAX_LIST_LIMIT = 500` with `has_more`) | `SkillTaxonomy::global().entries()` + `ats::list_skill_aliases(&db)` |
| `localats://sources` | `Candidate Sources` | `application/json` | Configured candidate sourcing channels | `ats::list_sources(&db)` |
| `localats://tags` | `Candidate Tags` | `application/json` | Normalized tags with candidate usage counts | `ats::list_tags(&db)` |

#### Resource Templates (`resources/templates/list` — 6 templates)

| URI Template | Name | MIME Type | Description | Backing Query & Behavior |
|---|---|---|---|---|
| `localats://jobs/{job_id}` | `Job Requisition` | `application/json` | Job metadata, ordered pipeline stages, and job notes | `ats::get_job(&db, &job_id)` + `db.list_stages_for_job` + `ats::list_job_notes` |
| `localats://jobs/{job_id}/board` | `Job Pipeline Board` | `application/json` | Ordered pipeline stages and candidate cards for a job | `ats::get_job_board(&db, &job_id)` (`NotFound` if job missing) |
| `localats://clients/{client_id}` | `Client Account` | `application/json` | Client details, client notes, and client jobs | `ats::get_client(&db, &client_id)` + `ats::list_client_notes` + `ats::list_jobs(&db, Some(&client_id), Some("active"))` |
| `localats://candidates/{candidate_id}` | `Candidate Profile` | `application/json` | Candidate profile, submissions, notes, and resume metadata (without full `raw_text`) | `ats::get_candidate_details(&db, &candidate_id)` projected with `include_resume_text = false` |
| `localats://candidates/{candidate_id}/resume` | `Candidate Latest Resume Text` | `text/plain` | Extracted plain text of the candidate's most recent resume (capped at `12,000` chars with a truncation notice directing callers to `get_resume_text` with `offset_chars=12000`) | `ats::get_latest_resume_for_candidate(&db, &candidate_id)` (`-32002` if candidate/resume/text missing) |
| `localats://resumes/{resume_id}/text` | `Resume Text by ID` | `text/plain` | Extracted plain text for a specific resume ID (capped at `12,000` chars with a truncation notice directing callers to `get_resume_text` with `offset_chars=12000`) | `ats::get_resume(&db, &resume_id)` (`-32002` if missing or empty `raw_text`) |

---

### 2.4 MCP Prompts (`prompts/list` & `prompts/get`)

Prompts assemble grounded ATS data directly from SQLite into structured `PromptMessage` turns so recruiters can launch repeatable workflows without manual copy-paste.

| Prompt Name | Arguments | Grounded Context Assembled | Workflow Output |
|---|---|---|---|
| `screen_candidates_for_job` | `job_id` (**required**, UUID string)<br>`search_query` (optional, string)<br>`limit` (optional, int, default `20`) | Job requisition + client fee/context + job notes + current job board (`stages` & `cards`); if `search_query` is provided, also runs `query_talent_pool(search_query, limit)` excluding already-submitted candidates | Structured fit scorecard for each candidate against job requirements, gaps/risks, recommended rating (`1..=5`), and suggested stage moves or new submissions |
| `interview_prep_brief` | `candidate_id` (**required**, UUID string)<br>`job_id` (optional, UUID string)<br>`event_id` (optional, UUID string) | Candidate profile (experience, education, skills) + candidate notes + latest resume text (capped at 12,000 chars) + target job requisition & notes (auto-selected if candidate has 1 active submission) + linked calendar event(s) & event notes | Interviewer/recruiter prep brief: candidate snapshot, career trajectory highlights, targeted technical/behavioral verification questions, areas to probe, and logistics |
| `pipeline_status_digest` | `client_id` (optional, UUID string)<br>`days_lookahead` (optional, int, default `7`) | `get_overview_data` (filtered by `client_id` if given) + per-stage counts + aging cards (`days_in_stage`) + upcoming calendar events for `[now, now + days_lookahead]` | Executive recruiting digest highlighting stage bottlenecks, stale candidates needing follow-up, open requisitions by client, and upcoming interviews/deadlines |
| `client_shortlist_summary` | `job_id` (**required**, UUID string)<br>`stage_types` (optional, string CSV, default `"shortlisted,interview,offer"`)<br>`min_rating` (optional, int `1..=5`) | Client account + job requisition + job board filtered to matching `stage_types` and `rating >= min_rating` + candidate profiles (experience, education, skills, location) and pinned notes | Polished, client-ready shortlist brief comparing top candidates, key strengths, compensation/location notes, and recommended next scheduling steps |

---

### 2.5 Core Facade Gap List (for Sub-phase 2A)

To make `crates/core/src/services/ats.rs` the **single source of truth** shared by `crates/mcp` and `crates/server` (and eliminate direct `db.*` calls and inconsistent `Result<_, String>` / `anyhow::Result<_>` handling in transport layers), Sub-phase 2A should add the following to `localats-core`:

1. **Unified `AtsError` Mapping Helper in `ats.rs`:**
   - Add `map_db_err(err: anyhow::Error) -> AtsError`:
     - Downcast `rusqlite::Error::SqliteFailure`: map `SQLITE_CONSTRAINT_UNIQUE` / `SQLITE_CONSTRAINT_PRIMARYKEY` / `SQLITE_CONSTRAINT_CHECK` to `AtsError::Validation`, `SQLITE_CONSTRAINT_FOREIGNKEY` to `AtsError::Validation` (or `NotFound` when referencing nonexistent parent IDs), and `QueryReturnedNoRows` to `AtsError::NotFound`.
     - Map `"not found"` error strings to `AtsError::NotFound`, known validation messages (`"cannot be empty"`, `"invalid"`, `"must be between"`, `"cannot be before"`, `"cannot be deleted"`, `"duplicate"`) to `AtsError::Validation`, and everything else to `AtsError::Internal`.
   - Expose `Result<T, AtsError>` facade functions (keeping existing `Result<T, String>` wrappers or migrating `crates/server` routes cleanly in lockstep).

2. **Partial-Update (Patch) Models & Merge Helpers in `ats.rs`:**
   - Currently `Database::update_client`, `Database::update_job`, and `Database::update_candidate_profile` perform full-row overwrites (`UpdateClient`, `UpdateJob`, `UpdateCandidateProfile`), whereas `Database::update_calendar_event` already supports partial updates (`UpdateCalendarEvent`).
   - Add `PatchClient`, `PatchJob`, and `PatchCandidateProfile` structs (using `Option<T>` for non-null fields and `Option<Option<T>>` for nullable fields) plus transactional/validated helpers:
     - `ats::patch_client(db, client_id, PatchClient) -> Result<Client, AtsError>`
     - `ats::patch_job(db, job_id, PatchJob) -> Result<Job, AtsError>`
     - `ats::patch_candidate(db, candidate_id, PatchCandidateProfile) -> Result<CandidateProfile, AtsError>`

3. **Domain Completeness Wrappers in `ats.rs` (Currently Bypassed Directly to `db.*` in `crates/server`):**
   - **Overview & Jobs:**
     - `ats::get_job_board(db, job_id)`: check `db.get_job(job_id)` first and return `AtsError::NotFound` if missing (currently returns empty stages/cards).
     - `ats::list_clients(db, status_filter)`, `ats::get_client(db, client_id)`, `ats::create_client(db, NewClient)`.
     - `ats::list_jobs(db, client_id, status_filter)`, `ats::get_job(db, job_id)`, `ats::create_job(db, NewJob)` (validate non-empty `title`, verify `client_id` exists).
     - `ats::update_job_pipeline(db, job_id, UpdateJobPipeline)`.
   - **Candidates, Applications & Resumes:**
     - `ats::create_candidate(db, NewCandidateProfile)` (validate non-empty `first_name`, map email uniqueness error to `AtsError::Validation`).
     - `ats::query_talent_pool_paged(db, query, source, status, limit, offset) -> Result<(Vec<CandidatePoolEntry>, bool), AtsError>` (add SQL `OFFSET` support in `db/candidates/search.rs` instead of only `LIMIT`).
     - `ats::get_resume(db, resume_id)` and `ats::get_latest_resume_for_candidate(db, candidate_id)`.
     - `ats::submit_candidate_to_job(db, NewJobApplication)`, `ats::move_candidate_stage(db, application_id, target_stage_id, new_position)`, `ats::update_application_rating(db, application_id, rating)`, `ats::update_application_status(db, application_id, status)`.
     - `ats::preview_ingest_resumes(db, paths)`, `ats::commit_ingest_resumes(db, items, source, job_id, require_staged_dir)`, `ats::reparse_candidate_resume(db, candidate_id, resume_id, ocr_engine)`.
   - **Notes (Missing Delete/List & Event Note Wrappers):**
     - `ats::list_candidate_notes`, `ats::delete_candidate_note`
     - `ats::list_client_notes`, `ats::delete_client_note`
     - `ats::list_job_notes`, `ats::delete_job_note`
     - `ats::list_event_notes`, `ats::add_event_note`, `ats::update_event_note`, `ats::delete_event_note`
   - **Taxonomy, Sources, Tags & Skill Aliases:**
     - `ats::list_sources`, `ats::create_source`, `ats::update_source`, `ats::delete_source`
     - `ats::list_tags`, `ats::create_tag`, `ats::update_tag`, `ats::delete_tag`
     - `ats::list_skill_aliases`, `ats::upsert_skill_alias`, `ats::delete_skill_alias`
     - `ats::normalize_skills(db, skills, text)` (wrapping `SkillTaxonomy::global()` + `db.list_skill_aliases()`)
     - `ats::retag_all_candidates(db)`
   - **Calendar & Settings:**
     - `ats::list_calendar_events`, `ats::get_calendar_event`, `ats::create_calendar_event`, `ats::update_calendar_event`, `ats::delete_calendar_event`
     - `ats::get_ocr_engine(db)` and `ats::set_ocr_engine(db, engine)` (validate strictly against `"ocria-nano" | "tesseract" | "indra-ocr" | "off"` rather than `OcrEngine::from_str_lossy` silently falling back to `OcriaNano`).

4. **Referential Integrity & Existence Checks to Tighten in `crates/core/src/db/`:**
   - **`move_candidate_stage` ([applications.rs](../crates/core/src/db/candidates/applications.rs)):** Verify `pipeline_stages.job_id == job_applications.job_id` before moving an application so a stage ID from another job cannot corrupt the board.
   - **`submit_candidate_to_job` ([applications.rs](../crates/core/src/db/candidates/applications.rs)):** When `current_stage_id` is explicitly provided, verify that stage belongs to `app.job_id`.
   - **`delete_client`, `delete_job`, `delete_candidate`, `delete_job_application`, `delete_candidate_resume`:** Ensure `AtsError::NotFound` is returned uniformly when the target ID does not exist.
