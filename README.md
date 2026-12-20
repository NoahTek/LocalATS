# LocalATS

A lightweight, local-first Applicant Tracking System (ATS) built for solo recruiter workflows on modest hardware.

LocalATS runs natively as a desktop app (Tauri v2) or as a single-binary local web server (`localats-server`), backed by an embedded SQLite database with FTS5 full-text search—no Docker, external database, or cloud account required.

## Highlights

- **Ultra-low footprint**: Designed for < 100 MB RAM and smooth performance on 8 GB Windows 11 and Linux machines.
- **Local-first storage**: All candidate data, notes, and extracted resume text live locally in SQLite (`FTS5` + `JSON1`).
- **Pipeline & Inspector**: Track submissions across job stages, jump directly to candidates or stages, and use a resizable/maximizable candidate inspector.
- **Fast Search**: SQLite FTS5 candidate search with boolean operator support, global quick-jump search, and talent pool filtering.
- **Resume Parsing**: Automatic text extraction for `.pdf`, `.docx`, and legacy `.doc` resumes.
- **Tags, Sources & CSV Export**: Normalized candidate tags, customizable candidate sources, and CSV export from the talent pool.
- **Notes & Calendar**: Pinned and submission-tagged candidate notes, plus built-in calendar event scheduling and calendar view.

## Installation

### Prebuilt Releases
Download the latest installer or package for your platform from [GitHub Releases](../../releases):
- **Windows**: `.exe` (NSIS) or `.msi`
- **Linux**: `.deb`, `.rpm`, or `.AppImage`

### Standalone Web Server
If you prefer running LocalATS in your browser, you can build and run `localats-server`, which embeds the frontend assets into a single binary:

```bash
pnpm install
pnpm server:build
./target/release/localats-server
```

## Tech Stack

- **Core & Server**: Rust, `rusqlite` (bundled SQLite with FTS5), `axum`, `tokio`
- **Desktop Shell**: Tauri v2
- **Frontend**: Svelte 5, TypeScript, Tailwind CSS v4, Vite

## Project Structure

- `crates/core` — Domain logic, SQLite storage, FTS5 search, and resume text extraction (`localats-core`)
- `crates/server` — Standalone HTTP server with embedded UI (`localats-server`)
- `crates/mcp` — Model Context Protocol (MCP) server for AI assistants (`localats-mcp`)
- `src-tauri` — Tauri v2 desktop application shell
- `ui/` — Frontend web application (`localats-ui`)

## MCP Server

LocalATS includes a standalone MCP server (`localats-mcp`) supporting `stdio` and Streamable HTTP (`/mcp`) transports, `--read-only` mode, `localats://*` resources, and recruiter workflow prompts. See [docs/mcp-usage.md](docs/mcp-usage.md) for build instructions, CLI flags, environment variables, and client configurations (Claude Desktop, Cursor, T3 Code / Claude Code).

## Development

### Prerequisites
- Rust toolchain (`cargo`)
- Node.js & `pnpm`
- [Tauri v2 system prerequisites](https://v2.tauri.app/start/prerequisites/) (for desktop builds)

### Commands

```bash
# Install frontend dependencies
pnpm install

# Run the Tauri desktop app in dev mode
pnpm dev

# Or run the standalone server and UI separately
pnpm server:dev
pnpm ui:dev

# Type-check / lint frontend and run Rust tests
pnpm ui:check
cargo test
```

### Building

```bash
# Desktop app release build
pnpm build

# Standalone server release build (builds UI first)
pnpm server:build
```
