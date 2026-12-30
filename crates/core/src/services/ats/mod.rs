use std::fmt;

mod calendar;
mod candidates;
mod clients;
mod jobs;
mod notes;
mod resumes;
mod taxonomy;

#[cfg(test)]
mod tests;

pub use calendar::*;
pub use candidates::*;
pub use clients::*;
pub use jobs::*;
pub use notes::*;
pub use resumes::*;
pub use taxonomy::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AtsError {
    NotFound(String),
    Validation(String),
    Internal(String),
}

impl fmt::Display for AtsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) | Self::Validation(msg) | Self::Internal(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for AtsError {}

impl From<AtsError> for String {
    fn from(err: AtsError) -> Self {
        err.to_string()
    }
}

/// Classify an `anyhow::Error` from `Database` or `services::resume` into `AtsError`.
pub fn map_db_err(err: anyhow::Error) -> AtsError {
    if let Some(sqlite_err) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<rusqlite::Error>())
    {
        match sqlite_err {
            rusqlite::Error::QueryReturnedNoRows => {
                return AtsError::NotFound(format!("{err:#}"));
            }
            rusqlite::Error::SqliteFailure(ffi_err, _)
                if ffi_err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                return AtsError::Validation(format!("{err:#}"));
            }
            _ => {}
        }
    }
    map_ats_err_str(&format!("{err:#}"))
}

/// Classify a string error message into `AtsError`.
fn map_ats_err_str(msg: &str) -> AtsError {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("not found") {
        AtsError::NotFound(msg.to_string())
    } else if lower.contains("cannot be empty")
        || lower.contains("must not be empty")
        || lower.contains("invalid")
        || lower.contains("must be between")
        || lower.contains("cannot be before")
        || lower.contains("cannot be deleted")
        || lower.contains("duplicate")
        || lower.contains("already exists")
        || lower.contains("unique constraint")
        || lower.contains("foreign key constraint")
        || lower.contains("check constraint")
    {
        AtsError::Validation(msg.to_string())
    } else {
        AtsError::Internal(msg.to_string())
    }
}

pub(super) fn merge_opt_text(
    existing: Option<String>,
    patch: Option<Option<String>>,
) -> Option<String> {
    match patch {
        None => existing,
        Some(None) => None,
        Some(Some(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
    }
}

pub(super) fn merge_opt_copy<T>(existing: Option<T>, patch: Option<Option<T>>) -> Option<T> {
    match patch {
        None => existing,
        Some(val) => val,
    }
}

#[cfg(test)]
mod chain_tests {
    use super::*;

    #[test]
    fn map_db_err_inspects_wrapped_error_chain() {
        let wrapped_no_rows =
            anyhow::Error::new(rusqlite::Error::QueryReturnedNoRows).context("loading record");
        assert!(matches!(map_db_err(wrapped_no_rows), AtsError::NotFound(_)));

        let wrapped_constraint = anyhow::Error::new(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ConstraintViolation,
                extended_code: std::num::NonZero::new(rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
                    .expect("non-zero"),
            },
            None,
        ))
        .context("inserting candidate");
        assert!(matches!(
            map_db_err(wrapped_constraint),
            AtsError::Validation(_)
        ));

        let wrapped_busy = anyhow::Error::new(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::DatabaseBusy,
                extended_code: std::num::NonZero::new(rusqlite::ffi::SQLITE_BUSY)
                    .expect("non-zero"),
            },
            None,
        ))
        .context("updating resume");
        assert!(matches!(map_db_err(wrapped_busy), AtsError::Internal(_)));
    }
}
