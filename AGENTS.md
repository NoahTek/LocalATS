# AGENTS.md

## Workspace Layout
- **Rust (Cargo workspace)**: `crates/core`, `crates/server` (`localats-server`), and `src-tauri` (see `Cargo.toml`).
- **Frontend (pnpm workspace)**: `ui/` (`localats-ui`), managed via `pnpm-workspace.yaml` and root `package.json`.
- **Test fixtures**: `testdata/` is a symlink to `/home/manu/Projects/ats-ai/testdata` (assumes that sibling directory exists locally).

## Common Commands
- **Frontend check**: `pnpm ui:check`
- **Frontend dev / build**: `pnpm ui:dev` / `pnpm ui:build`
- **Server dev**: `pnpm server:dev` (`cargo run -p localats-server`)
- **Server release build**: `pnpm server:build` (runs `pnpm ui:build` first, then `cargo build -p localats-server --release`)
- **Tauri dev / build**: `pnpm dev` / `pnpm build`
- **Rust tests**: `cargo test`

## Verification
- Run `cargo test` for Rust changes and `pnpm ui:check` for frontend changes.
