# LocalATS

A lightweight, local-first Applicant Tracking System (ATS) built for solo recruiter workflows on modest hardware.

LocalATS runs natively as a desktop app (Tauri v2) or as a single-binary local web server (`localats-server`), backed by an embedded SQLite database with FTS5 full-text search—no Docker, external database, or cloud account required.

## Highlights

- **Ultra-low footprint**: Designed for < 100 MB RAM and smooth performance on 8 GB Windows 11 and Linux machines.
- **Local-first storage**: All candidate data, notes, and extracted resume text live locally in SQLite (`FTS5` + `JSON1`).
- **Pipeline & Inspector**: Track submissions across job stages with searchable candidate submission and optional ratings, jump directly to candidates or stages, and use a resizable/maximizable candidate inspector.
- **Fast Search & Navigation**: SQLite FTS5 candidate search with boolean operator support, a global command palette for quick-jump search, talent pool filtering, and sidebar resume ingest progress.
- **Resume Parsing & Attachments**: Automatic text extraction for `.pdf`, `.docx`, and legacy `.doc` resumes (with optional OCR engine selection), plus job description file attachments.
- **Tags, Sources & CSV Export**: Normalized candidate tags, customizable candidate sources, and CSV export from the talent pool.
- **Notes & Calendar**: Pinned and submission-tagged candidate notes, built-in calendar event scheduling with unscheduled events and agenda note previews, and a calendar view.
- **Desktop-to-Server Sync & Storage**: Optional last-write-wins (LWW) SQLite and blob/attachment sync between the Tauri desktop app and a `localats-server` instance, using soft-delete tombstones, OS keyring token storage, orphaned/tombstone blob cleanup, and a Storage & Sync UI.
- **Desktop, Themes & Web Auth**: Persistent window state in the Tauri desktop app, multiple theme presets (including the Zenwritten monochrome preset), and bearer-token authentication (with an in-app auth modal) for non-loopback `localats-server` deployments.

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

### Configuration (Environment Variables)

| Variable | Description | Default |
| --- | --- | --- |
| `LOCALATS_BIND` | Address and port for `localats-server` | `127.0.0.1:3000` |
| `LOCALATS_TOKEN` | Bearer token required when binding to a non-loopback address (prompted via the web UI auth modal) | Unset |
| `LOCALATS_ALLOW_INSECURE_BIND` | Set to `1` to allow unauthenticated non-loopback binding | Unset |
| `LOCALATS_ALLOW_INSECURE_HTTP` | Set to `1` to allow non-loopback plain `http://` URLs for desktop-to-server sync | Unset |
| `LOCALATS_DATA_DIR` | Custom directory for the SQLite database and stored attachments | OS local data dir + `LocalATS` |
| `LOCALATS_SEED` | Seed demo data on an empty database (`1`, `true`, `yes` to enable; any other value disables) | `true` |
| `LOCALATS_OCR_ENGINE` | Default OCR engine for resume extraction when not overridden in app settings (e.g. `indra-ocr`, `off`) | `ocria-nano` |

### Docker / Homelab Deployment

LocalATS includes a multi-stage [`Dockerfile`](Dockerfile), [`.dockerignore`](.dockerignore), [`docker-compose.yml`](docker-compose.yml), and [`.env.example`](.env.example). Prebuilt images are published to `ghcr.io/noahtek/localats` on pushes to `main` and `v*` tags via [`.github/workflows/docker.yml`](.github/workflows/docker.yml).

> **Why `0.0.0.0:3000` inside the container?** When bound to a loopback address (`127.0.0.1`), `localats-server` enforces loopback-only `Host`/`Origin` headers and rejects reverse-proxied hostnames like `ats.homeserver`. Running with `LOCALATS_BIND=0.0.0.0:3000` plus a required `LOCALATS_TOKEN` works cleanly behind Caddy while publishing only on `127.0.0.1:<port>` on the host.

1. **Create a folder and configure `.env`:**
   ```bash
   mkdir -p ~/localats/data
   cp docker-compose.yml .env.example ~/localats/
   cp ~/localats/.env.example ~/localats/.env
   ```
   Edit `~/localats/.env` and set a strong `LOCALATS_TOKEN`.
   - *(Optional)* Set `LOCALATS_DATA_HOST_DIR=/path/on/other-drive` to store the SQLite DB and uploaded files on a different mounted drive instead of `./data`.
   - *(Optional)* Set `LOCALATS_UID` and `LOCALATS_GID` to match the host user owning the data directory (defaults to `1000:1000`).
   - *(Optional)* Pin a specific version tag via `LOCALATS_IMAGE=ghcr.io/noahtek/localats:<version>`, or build locally with `docker build -t localats-server:local .` and set `LOCALATS_IMAGE=localats-server:local`.

2. **Start the container:**
   ```bash
   cd ~/localats && docker compose up -d
   ```
3. **Backups & upgrades:** Run `docker compose pull && docker compose up -d` inside `~/localats/` to upgrade. For consistent SQLite backups, stop the container briefly (or use SQLite's online backup API) before copying `~/localats/data/`.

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

LocalATS includes a standalone MCP server (`localats-mcp`) supporting `stdio` and Streamable HTTP (`/mcp`) transports, `--read-only` mode, `localats://*` resources, and recruiter workflow prompts. Release builds bundle `localats-mcp` as a sidecar alongside the desktop installers and also publish standalone binaries on GitHub Releases. See [docs/mcp-usage.md](docs/mcp-usage.md) for build instructions, CLI flags, environment variables, and client configurations (Claude Desktop, Cursor, T3 Code / Claude Code).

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

# Type-check / lint frontend and run unit/E2E tests
pnpm ui:check
pnpm ui:test
pnpm ui:e2e

# Build UI assets first when running workspace tests (localats-server embeds ui/dist)
pnpm ui:build
cargo test --workspace
```

### Building

```bash
# Desktop app release build
pnpm build

# Standalone server release build (builds UI first)
pnpm server:build
```
