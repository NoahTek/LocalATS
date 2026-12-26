use std::path::PathBuf;
use std::time::Duration;

pub mod db;
pub mod models;
pub mod seed;
pub mod services;

pub use db::Database;
pub use models::*;

const STAGING_DIR_TTL: Duration = Duration::from_secs(3600);

/// Return whether sample data seeding is enabled by `LOCALATS_SEED`.
///
/// Defaults to `true` when unset; when set, accepts `1`, `true`, or `yes`
/// (case-insensitive).
pub fn should_seed_from_env() -> bool {
    match std::env::var("LOCALATS_SEED") {
        Ok(val) => matches!(
            val.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        ),
        Err(_) => true,
    }
}

/// Perform shared startup maintenance: prune stale staging directories (1h TTL)
/// and optionally seed demo data when `seed_env` is true and `LOCALATS_SEED`
/// allows it.
pub fn init_app_runtime(db: &Database, seed_env: bool) -> anyhow::Result<()> {
    services::resume::cleanup_stale_staging_dirs(STAGING_DIR_TTL);
    services::files::cleanup_stale_dirs(&get_app_data_dir().join("tmp"), STAGING_DIR_TTL);
    if seed_env && should_seed_from_env() {
        seed::seed_sample_data_if_empty(db)?;
    }
    Ok(())
}

/// Run default startup maintenance (cleanup stale staging dirs + env-controlled seeding).
pub fn run_startup_maintenance(db: &Database) -> anyhow::Result<()> {
    init_app_runtime(db, true)
}

/// Resolve the LocalATS data directory, respecting `LOCALATS_DATA_DIR` if set.
pub fn get_app_data_dir() -> PathBuf {
    if let Some(custom) = std::env::var_os("LOCALATS_DATA_DIR") {
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
    }
    let mut dir = dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| PathBuf::from("./data"));
    dir.push("LocalATS");
    dir
}
