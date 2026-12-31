use localats_core::db::Database;

mod concurrency;
mod error;
mod files;
mod pagination;
mod rate_limit;
mod security;
mod staging;
#[cfg(test)]
mod tests;

pub(crate) use concurrency::{acquire_heavy_work_permit, run_blocking, run_heavy_blocking};
pub(crate) use error::{map_db_err, redact_response_error, ApiError, ErrorBody};
pub(crate) use files::{serve_file_response, serve_managed_file, TempDirGuard};
pub(crate) use pagination::{
    paginate_vec, resolve_pagination, ClientJobNoteBody, UpdateNoteBody, DEFAULT_LIST_LIMIT,
    MAX_LIST_LIMIT,
};
pub(crate) use rate_limit::{
    AuthRateLimiter, AUTH_RATE_LIMIT_MAX_ENTRIES, AUTH_RATE_LIMIT_MAX_FAILURES,
    AUTH_RATE_LIMIT_WINDOW,
};
pub(crate) use security::{
    constant_time_eq, host_guard, security_guard, SecurityGuardState, DEFAULT_REQUEST_TIMEOUT,
    UPLOAD_REQUEST_TIMEOUT,
};
pub(crate) use staging::{
    check_staging_quota_with_limits, ensure_dir_staging_quota, mark_file_server_stored_with_retry,
    measure_staging_usage, MAX_STAGING_TOTAL_BYTES, MAX_STAGING_TOTAL_FILES,
};

#[derive(Clone)]
pub struct ServerState {
    pub db: Database,
    pub auth_token: Option<String>,
    pub loopback_only: bool,
}
