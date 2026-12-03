# LocalATS

A lightweight, local-first Applicant Tracking System (ATS) tailored for solo recruiter workflows on low-spec hardware.

## Goals
- Ultra-low memory footprint (< 100 MB RAM) suitable for 8 GB Windows 11 machines.
- Local-first architecture (embedded SQLite with FTS5 search).
- Snappy candidate pipeline tracking, notes, and resume handling.
- Zero server/Docker overhead.

## Project Structure
- `crates/core` — Core domain logic and storage
- `crates/server` — HTTP server (`localats-server`)
- `src-tauri` — Tauri desktop application shell
- `ui/` — Frontend (`localats-ui`)

## Development

### Prerequisites
- Rust toolchain (`cargo`)
- Node.js & `pnpm`
- Tauri v2 system dependencies (for desktop builds)

### Commands
```bash
# Install frontend dependencies
pnpm install

# Run the Tauri desktop app in dev mode
pnpm dev

# Or run server and UI separately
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
