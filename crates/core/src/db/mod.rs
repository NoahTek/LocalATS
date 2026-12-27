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
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::get_app_data_dir;

pub const DEFAULT_SCHEMA: &str = include_str!("schema.sql");
pub(super) const CURRENT_SCHEMA_VERSION: i64 = 7;

/// Generate a time-ordered UUIDv7 string for synced entity primary keys.
pub fn new_uuid_v7() -> String {
    uuid::Uuid::now_v7().to_string()
}

#[derive(Clone)]
pub struct Database {
    pub(super) writer: Arc<Mutex<Connection>>,
    pub(super) reader: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn new(conn: Connection) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        let writer = Arc::new(Mutex::new(conn));
        let db = Self {
            reader: Arc::clone(&writer),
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
            reader: Arc::clone(&writer),
            writer,
        };
        init_db.init_schema()?;

        let reader = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("Failed to open SQLite reader connection at {:?}", path))?;
        reader.busy_timeout(Duration::from_secs(5))?;
        reader.execute_batch("PRAGMA query_only = ON;")?;

        Ok(Self {
            writer: init_db.writer,
            reader: Arc::new(Mutex::new(reader)),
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

    pub(super) fn write_conn(&self) -> MutexGuard<'_, Connection> {
        self.writer
            .lock()
            .expect("Database writer mutex poisoned: a previous thread panicked while holding the write lock")
    }

    pub(super) fn read_conn(&self) -> MutexGuard<'_, Connection> {
        self.reader
            .lock()
            .expect("Database reader mutex poisoned: a previous thread panicked while holding the read lock")
    }

    /// Read a persisted application setting by key.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.read_conn();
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
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}
