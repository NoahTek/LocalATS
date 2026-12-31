use std::sync::{Arc, OnceLock};

use localats_core::db::Database;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::error::ApiError;

const MAX_CONCURRENT_HEAVY_WORK: usize = 2;

fn heavy_work_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_HEAVY_WORK)))
}

pub(crate) async fn acquire_heavy_work_permit() -> Result<OwnedSemaphorePermit, ApiError> {
    heavy_work_semaphore()
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| ApiError::internal("Heavy work limiter closed"))
}

pub(crate) async fn run_blocking<F, T>(db: &Database, f: F) -> Result<T, ApiError>
where
    F: FnOnce(Database) -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    let db = db.clone();
    tokio::task::spawn_blocking(move || f(db))
        .await
        .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))?
}

pub(crate) async fn run_heavy_blocking<F, T>(db: &Database, f: F) -> Result<T, ApiError>
where
    F: FnOnce(Database) -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    let permit = acquire_heavy_work_permit().await?;
    let db = db.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        f(db)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))?
}
