mod backup;
mod core_entities;
mod helpers;
mod related_entities;
mod schema;

use anyhow::{Context, Result};
use rusqlite::Connection;

pub(super) use backup::backup_db_before_v5;
pub(super) use schema::needs_v5_migration;

use helpers::IdMaps;

/// Transactionally migrate any legacy v0..v4 SQLite database to the v5 UUIDv7 schema.
pub(super) fn migrate_to_v5(conn: &mut Connection) -> Result<()> {
    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let tables_before = schema::existing_tables(conn)?;

    // Disable FK enforcement outside the transaction while swapping tables.
    conn.execute("PRAGMA foreign_keys = OFF", [])
        .context("Failed to disable foreign keys for v5 migration")?;

    let migration_result = (|| -> Result<()> {
        let tx = conn
            .transaction()
            .context("Failed to begin v4 -> v5 migration transaction")?;

        let renamed = schema::prepare_v5_tables(&tx, &tables_before)?;
        let mut ids = IdMaps::default();

        // Tier 0: independent lookup and root tables
        if renamed.contains("app_settings") {
            core_entities::migrate_app_settings(&tx)?;
        }
        if renamed.contains("skill_aliases") {
            core_entities::migrate_skill_aliases(&tx)?;
        }
        if renamed.contains("clients") {
            core_entities::migrate_clients(&tx, &mut ids.clients)?;
        }
        if renamed.contains("candidate_sources") {
            core_entities::migrate_candidate_sources(&tx, &mut ids.sources)?;
        }
        if renamed.contains("tags") {
            core_entities::migrate_tags(&tx, &mut ids.tags)?;
        }

        // Tier 1: entities referencing Tier 0
        if renamed.contains("jobs") {
            core_entities::migrate_jobs(&tx, &ids.clients, &mut ids.jobs)?;
        }
        if renamed.contains("candidate_profiles") {
            core_entities::migrate_candidate_profiles(&tx, &ids.sources, &mut ids.candidates)?;
        }
        if renamed.contains("client_notes") {
            helpers::migrate_simple_notes(&tx, "client_notes", "client_id", &ids.clients)?;
        }

        // Tier 2: entities referencing Tier 1
        if renamed.contains("pipeline_stages") {
            related_entities::migrate_pipeline_stages(&tx, &ids.jobs, &mut ids.stages)?;
        }
        if renamed.contains("job_notes") {
            helpers::migrate_simple_notes(&tx, "job_notes", "job_id", &ids.jobs)?;
        }
        if renamed.contains("job_attachments") {
            related_entities::migrate_job_attachments(&tx, &ids.jobs)?;
        }
        if renamed.contains("candidate_resumes") {
            related_entities::migrate_candidate_resumes(&tx, &ids.candidates)?;
        }
        if renamed.contains("candidate_tags") {
            related_entities::migrate_candidate_tags(&tx, &ids.candidates, &ids.tags)?;
        }

        // Tier 3: applications linking jobs, candidates, and stages
        if renamed.contains("job_applications") {
            related_entities::migrate_job_applications(
                &tx,
                &ids.jobs,
                &ids.candidates,
                &ids.stages,
                &mut ids.apps,
            )?;
        }

        // Tier 4: candidate notes and calendar events
        if renamed.contains("candidate_notes") {
            related_entities::migrate_candidate_notes(&tx, &ids.candidates, &ids.apps)?;
        }
        if renamed.contains("calendar_events") {
            related_entities::migrate_calendar_events(
                &tx,
                &ids.candidates,
                &ids.jobs,
                &ids.apps,
                &ids.clients,
                &mut ids.events,
            )?;
        }

        // Tier 5: notes attached to calendar events
        if renamed.contains("event_notes") {
            helpers::migrate_simple_notes(&tx, "event_notes", "calendar_event_id", &ids.events)?;
        }

        schema::drop_legacy_tables(&tx, renamed)?;
        schema::finalize_v5_migration(&tx, user_version, &tables_before, &ids.candidates)?;

        tx.commit()
            .context("Failed to commit v4 -> v5 migration transaction")?;
        Ok(())
    })();

    let _ = conn.execute("PRAGMA foreign_keys = ON", []);
    migration_result?;

    Ok(())
}
