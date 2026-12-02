use std::path::PathBuf;

pub mod db;
pub mod models;
pub mod seed;
pub mod services;

pub use db::Database;
pub use models::*;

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
