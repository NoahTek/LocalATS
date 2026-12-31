mod calendar;
mod candidates;
mod clients;
mod fts;
mod jobs;
mod migrate_v5;
mod migrate_v6;
mod migrate_v7;
mod migrations;
mod notes;
mod patch;
mod resumes;
mod skill_aliases;
mod storage;
pub(crate) mod sync;
mod tags_sources;

#[cfg(test)]
mod tests;

pub use sync::{
    is_terminal_conflict_reason, normalize_sync_timestamp, now_sync_timestamp,
    parse_sync_timestamp, SYNC_LAST_PULL_SEQ_KEY, SYNC_SERVER_SEQ_KEY,
};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::get_app_data_dir;

pub const DEFAULT_SCHEMA: &str = include_str!("schema.sql");
pub(super) const CURRENT_SCHEMA_VERSION: i64 = 7;
const READ_POOL_SIZE: usize = 4;

/// Generate a time-ordered UUIDv7 string for synced entity primary keys.
pub fn new_uuid_v7() -> String {
    uuid::Uuid::now_v7().to_string()
}

struct ReadPoolInner {
    idle: Vec<Connection>,
    created: usize,
}

pub(super) struct ReadPool {
    path: PathBuf,
    max_size: usize,
    state: Mutex<ReadPoolInner>,
    available: Condvar,
}

impl ReadPool {
    fn open_reader(path: &Path) -> Result<Connection> {
        let reader = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("Failed to open SQLite reader connection at {:?}", path))?;
        reader.busy_timeout(Duration::from_secs(5))?;
        reader.execute_batch("PRAGMA query_only = ON;")?;
        Ok(reader)
    }

    fn new(path: &Path, max_size: usize) -> Result<Self> {
        let initial = Self::open_reader(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            max_size,
            state: Mutex::new(ReadPoolInner {
                idle: vec![initial],
                created: 1,
            }),
            available: Condvar::new(),
        })
    }

    fn try_acquire(&self) -> Result<Connection> {
        let mut state = self.state.lock().map_err(|_| {
            anyhow::anyhow!(
                "Database reader pool mutex poisoned: a previous thread panicked while accessing the pool"
            )
        })?;
        loop {
            if let Some(conn) = state.idle.pop() {
                return Ok(conn);
            }
            if state.created < self.max_size {
                state.created += 1;
                drop(state);
                match Self::open_reader(&self.path) {
                    Ok(conn) => return Ok(conn),
                    Err(err) => {
                        // Restore the reserved slot without clearing poison or panicking.
                        let mut state = self
                            .state
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        state.created = state.created.saturating_sub(1);
                        self.available.notify_one();
                        return Err(err);
                    }
                }
            }
            state = self.available.wait(state).map_err(|_| {
                anyhow::anyhow!(
                    "Database reader pool mutex poisoned: a previous thread panicked while waiting for a reader connection"
                )
            })?;
        }
    }

    fn release(&self, conn: Connection) {
        // Never panic inside Drop (which would abort during unwinding); preserve the poison flag.
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.idle.push(conn);
        self.available.notify_one();
    }
}

#[derive(Clone)]
pub(super) enum ReaderSource {
    SharedWriter(Arc<Mutex<Connection>>),
    Pool(Arc<ReadPool>),
}

pub(super) enum ReadConnGuard<'a> {
    Shared(MutexGuard<'a, Connection>),
    Pooled {
        pool: &'a ReadPool,
        conn: Option<Connection>,
    },
}

impl Deref for ReadConnGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Shared(guard) => guard,
            Self::Pooled { conn, .. } => conn.as_ref().expect("reader connection already returned"),
        }
    }
}

impl DerefMut for ReadConnGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Shared(guard) => guard,
            Self::Pooled { conn, .. } => conn.as_mut().expect("reader connection already returned"),
        }
    }
}

impl Drop for ReadConnGuard<'_> {
    fn drop(&mut self) {
        if let Self::Pooled { pool, conn } = self {
            if let Some(conn) = conn.take() {
                pool.release(conn);
            }
        }
    }
}

#[derive(Clone)]
pub struct Database {
    pub(super) writer: Arc<Mutex<Connection>>,
    pub(super) reader: ReaderSource,
}

impl Database {
    pub fn new(conn: Connection) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        let writer = Arc::new(Mutex::new(conn));
        let db = Self {
            reader: ReaderSource::SharedWriter(Arc::clone(&writer)),
            writer,
        };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let writer = Connection::open(path)
            .with_context(|| format!("Failed to open SQLite database at {:?}", path))?;
        writer.busy_timeout(Duration::from_secs(5))?;

        let user_version: i64 = writer.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if user_version < 5 && migrate_v5::needs_v5_migration(&writer)? {
            migrate_v5::backup_db_before_v5(&writer, path)?;
        } else if (1..6).contains(&user_version) {
            migrate_v6::backup_db_before_v6(&writer, path)?;
        } else if user_version == 6 {
            migrate_v7::backup_db_before_v7(&writer, path)?;
        }

        let writer = Arc::new(Mutex::new(writer));
        let init_db = Self {
            reader: ReaderSource::SharedWriter(Arc::clone(&writer)),
            writer,
        };
        init_db.init_schema()?;

        let pool = ReadPool::new(path, READ_POOL_SIZE)?;

        Ok(Self {
            writer: init_db.writer,
            reader: ReaderSource::Pool(Arc::new(pool)),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn =
            Connection::open_in_memory().context("Failed to open in-memory SQLite database")?;
        Self::new(conn)
    }

    pub fn open_default() -> Result<Self> {
        let mut dir = get_app_data_dir();
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create application data directory at {:?}", dir))?;
        dir.push("local_ats.db");
        Self::open(dir)
    }

    pub(super) fn try_write_conn(&self) -> Result<MutexGuard<'_, Connection>> {
        self.writer.lock().map_err(|_| {
            anyhow::anyhow!(
                "Database writer mutex poisoned: a previous thread panicked while holding the write lock"
            )
        })
    }

    pub(super) fn try_read_conn(&self) -> Result<ReadConnGuard<'_>> {
        match &self.reader {
            ReaderSource::SharedWriter(writer) => writer.lock().map(ReadConnGuard::Shared).map_err(
                |_| {
                    anyhow::anyhow!(
                        "Database reader mutex poisoned: a previous thread panicked while holding the read lock"
                    )
                },
            ),
            ReaderSource::Pool(pool) => Ok(ReadConnGuard::Pooled {
                pool,
                conn: Some(pool.try_acquire()?),
            }),
        }
    }

    pub(super) fn write_conn(&self) -> MutexGuard<'_, Connection> {
        self.try_write_conn()
            .unwrap_or_else(|err| panic!("{err:#}"))
    }

    pub(super) fn read_conn(&self) -> ReadConnGuard<'_> {
        self.try_read_conn().unwrap_or_else(|err| panic!("{err:#}"))
    }

    /// Read a persisted application setting by key.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.try_read_conn()?;
        let val = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(val)
    }

    /// Persist an application setting key-value pair.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.try_write_conn()?;
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}
