use tokio::sync::{Mutex, MutexGuard};

use localats_core::db::Database;
use localats_core::seed::seed_sample_data_if_empty;
use tempfile::TempDir;

use localats_server::{build_router, ServerState};

pub static DATA_DIR_LOCK: Mutex<()> = Mutex::const_new(());

pub struct EnvVarGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
    _lock: MutexGuard<'static, ()>,
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(val) = self.prev.take() {
            std::env::set_var(self.key, val);
        } else {
            std::env::remove_var(self.key);
        }
    }
}

pub async fn setup_test_app(
    auth_token: Option<&str>,
    loopback_only: bool,
) -> (axum::Router, Database, TempDir, EnvVarGuard) {
    let lock = DATA_DIR_LOCK.lock().await;
    let prev = std::env::var_os("LOCALATS_DATA_DIR");
    let dir = tempfile::tempdir().expect("tempdir");
    std::env::set_var("LOCALATS_DATA_DIR", dir.path());
    let guard = EnvVarGuard {
        key: "LOCALATS_DATA_DIR",
        prev,
        _lock: lock,
    };

    let db = Database::open_in_memory().expect("in-memory db");
    seed_sample_data_if_empty(&db).expect("seed");
    let app = build_router(ServerState {
        db: db.clone(),
        auth_token: auth_token.map(str::to_string),
        loopback_only,
    });
    (app, db, dir, guard)
}
