# LocalATS MCP Server (`localats-mcp`)

`localats-mcp` exposes LocalATS's local SQLite ATS database, FTS5 search, pipeline management, resume ingestion, notes, calendar, and taxonomy over the Model Context Protocol (MCP). It supports both `stdio` (default, for local desktop/editor MCP hosts) and Streamable HTTP (`/mcp`, with loopback + Bearer token security).

---

## Building & Running

### Build a Release Binary

```bash
cargo build -p localats-mcp --release
# Binary output: ./target/release/localats-mcp
```

### Run Directly with Cargo

```bash
# Default stdio transport
cargo run -p localats-mcp --

# Read-only stdio mode with custom data directory
cargo run -p localats-mcp -- --read-only --data-dir /path/to/data

# Streamable HTTP transport on 127.0.0.1:3001
cargo run -p localats-mcp -- --transport http --bind 127.0.0.1:3001
```

---

## CLI Flags & Environment Variables

All flags can be passed on the command line or configured via environment variables (parsed by `clap` in `crates/mcp/src/main.rs`).

| CLI Flag | Environment Variable | Default | Description |
| :--- | :--- | :--- | :--- |
| `--data-dir <PATH>` | `LOCALATS_DATA_DIR` | OS local data dir + `LocalATS` | Override the LocalATS data directory (sets `LOCALATS_DATA_DIR`). |
| `--db-path <PATH>` | `LOCALATS_DB_PATH` | `<data_dir>/local_ats.db` | Path to a specific SQLite database file. |
| `--transport <stdio\|http>` | `LOCALATS_MCP_TRANSPORT` | `stdio` | MCP transport to serve (`stdio` or `http`). |
| `--bind <ADDR>` | `LOCALATS_BIND` | `127.0.0.1:3001` | Bind address for Streamable HTTP transport. |
| `--token <TOKEN>` | `LOCALATS_TOKEN` | *(unset)* | Optional Bearer authentication token for Streamable HTTP transport. |
| `--allowed-hosts <HOSTS>` | — | *(unset)* | Comma-separated list of allowed `Host` values for Streamable HTTP mode. When non-empty, this replaces the default loopback allowlist (`localhost`, `127.0.0.1`, `::1`). |
| `--ingest-root <PATH>` | `LOCALATS_INGEST_ROOTS` | *(unset)* | Allowed root directories for resume ingestion (`ingest_resumes`, `preview_ingest_resumes`), repeatable or comma-separated. Required unconditionally in `http` mode, and required by default in `stdio` mode unless `--allow-any-ingest-root` is set. |
| `--allow-any-ingest-root` | — | `false` | Explicitly allow ingesting resume files from any local path in `stdio` mode when no `--ingest-root` is set. Rejected in `http` mode. |
| `--allow-insecure-bind` | — | `false` | Allow binding Streamable HTTP transport to a non-loopback IP without a token. |
| `--read-only` | `LOCALATS_MCP_READ_ONLY` | `false` | Run in read-only mode (disables all mutating tools). |
| `--no-seed` | `LOCALATS_SEED` (core) | `false` | Disable automatic sample data seeding on an empty database (`LOCALATS_SEED=0\|false` also disables seeding in `localats-core`). |

> **Logging:** All logs are written to `stderr` (never `stdout`, which is reserved for JSON-RPC framing in `stdio` mode). Control verbosity with `RUST_LOG` (defaults to `info`).

---

## Client Configuration Examples

### Claude Desktop (`stdio`)

Add to `claude_desktop_config.json` (macOS: `~/Library/Application Support/Claude/claude_desktop_config.json`, Linux: `~/.config/Claude/claude_desktop_config.json`, Windows: `%APPDATA%\Claude\claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "localats": {
      "command": "/absolute/path/to/LocalATS/target/release/localats-mcp",
      "args": ["--no-seed"],
      "env": {
        "RUST_LOG": "warn"
      }
    }
  }
}
```

### Cursor (`stdio`)

Add to `.cursor/mcp.json` (project-level) or `~/.cursor/mcp.json` (global):

```json
{
  "mcpServers": {
    "localats": {
      "command": "/absolute/path/to/LocalATS/target/release/localats-mcp",
      "args": ["--read-only"]
    }
  }
}
```

### T3 Code / Claude Code (`stdio`)

Add to `.mcp.json` in your project root or user config:

```json
{
  "mcpServers": {
    "localats": {
      "type": "stdio",
      "command": "/absolute/path/to/LocalATS/target/release/localats-mcp",
      "args": []
    }
  }
}
```

### Streamable HTTP (`/mcp`)

Start the server:

```bash
./target/release/localats-mcp \
  --transport http \
  --bind 127.0.0.1:3001 \
  --token "your-secret-token"
```

Configure your MCP client (e.g. T3 Code / Claude Code / Cursor) to connect to `http://127.0.0.1:3001/mcp`:

```json
{
  "mcpServers": {
    "localats": {
      "type": "http",
      "url": "http://127.0.0.1:3001/mcp",
      "headers": {
        "Authorization": "Bearer your-secret-token"
      }
    }
  }
}
```

> **Health check:** `GET /health` returns `{"status":"ok"}`.

---

## Capabilities Overview

### Tool Domains (`crates/mcp/src/tools/`)

66 tools are organized across 8 modules:

- **Clients** (`clients.rs`): List, get, create, update, and soft-delete client accounts.
- **Jobs** (`jobs.rs`): Workspace overview (`get_overview`), plus list, get, create, update, and soft-delete job requisitions.
- **Pipeline** (`pipeline.rs`): View job boards (`get_job_board`), update middle pipeline stages (`update_job_pipeline`), submit candidates to jobs, move candidates across stages, update application status/ratings, and remove applications.
- **Candidates** (`candidates.rs`): FTS5 talent-pool search, get, create, update, and soft-delete candidate profiles.
- **Resumes** (`resumes.rs`): Direct ingest (`ingest_resumes`), staged preview/commit (`preview_ingest_resumes`, `commit_ingest_resumes`) for `.pdf`, `.docx`, `.doc`, `.rtf`, and `.zip` files, read extracted resume text (`get_resume_text`), re-parse (`reparse_candidate_resume`), manual text update, and soft-delete resumes.
- **Notes** (`notes.rs`): List, add, update (content/pin/link), and delete notes on candidates, clients, jobs, and calendar events.
- **Taxonomy** (`taxonomy.rs`): Manage candidate sources and tags, manage custom skill aliases, normalize/extract skills, and retag all candidates.
- **Calendar & Settings** (`calendar.rs`): List, get, create, update, and delete recruiting calendar events, plus read/write the active OCR engine setting (`get_ocr_engine`, `set_ocr_engine`).

### Resources (`localats://*`)

Static resources:
- `localats://overview` — Workspace overview
- `localats://jobs` — Active jobs
- `localats://clients` — Active clients
- `localats://calendar/events` — Calendar events
- `localats://taxonomy/skills` — Skill taxonomy
- `localats://sources` — Candidate sources
- `localats://tags` — Candidate tags

Templated resources:
- `localats://jobs/{job_id}` — Job requisition details
- `localats://jobs/{job_id}/board` — Job pipeline board
- `localats://clients/{client_id}` — Client account details
- `localats://candidates/{candidate_id}` — Candidate profile
- `localats://candidates/{candidate_id}/resume` — Latest candidate resume
- `localats://resumes/{resume_id}/text` — Extracted resume text by ID

### Recruiter Prompts

- `screen_candidates_for_job` — Assemble a job requisition, client context, pipeline board, and optional FTS5 search matches to score candidate fit.
- `interview_prep_brief` — Assemble a candidate dossier, latest resume excerpt, target job requisition, and linked calendar events into an interviewer prep brief.
- `pipeline_status_digest` — Generate an executive recruiting digest across active jobs, stage bottlenecks, aging candidates, and upcoming calendar events.
- `client_shortlist_summary` — Compile a client-ready candidate shortlist summary filtered by pipeline stage types and minimum rating.

---

## Safety & Concurrency Notes

- **Read-only mode (`--read-only` / `LOCALATS_MCP_READ_ONLY`):** Omits all mutating, ingestion, settings, and delete tools from `tools/list` and rejects any direct mutating `tools/call` at entry.
- **Cascading delete confirmation (`confirm: true`):** Top-level cascading deletes (`delete_client`, `delete_job`, `delete_candidate`) require `confirm: true` in their input payload to prevent accidental `ON DELETE CASCADE` data loss.
- **SQLite WAL sharing:** `localats-mcp` uses `localats-core`'s SQLite WAL configuration (`PRAGMA journal_mode = WAL`, `busy_timeout = 5s`), allowing concurrent reads alongside the Tauri desktop app (`src-tauri`) or `localats-server` while serializing writes safely.
- **HTTP security:** When bound to a loopback address (`127.0.0.1`, `::1`), Streamable HTTP enforces loopback `Host`/`Origin` checks against DNS rebinding and CSRF (passing a non-empty `--allowed-hosts` replaces the default loopback allowlist). Binding to a non-loopback address requires `--token` / `LOCALATS_TOKEN` unless `--allow-insecure-bind` is explicitly passed.
- **Ingest root restriction:** `--ingest-root <PATH>` (env: `LOCALATS_INGEST_ROOTS`, repeatable or comma-separated) is required unconditionally in `http` mode, which rejects `--allow-any-ingest-root`. In `stdio` mode, it is required by default for resume ingestion tools to prevent arbitrary local filesystem reads; pass `--allow-any-ingest-root` to opt out.
