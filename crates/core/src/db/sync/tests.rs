use chrono::{Duration, SecondsFormat};
use serde_json::json;

use crate::models::sync::MAX_PUSH_CHANGES;
use crate::models::{
    EmploymentType, JobStatus, NewCandidateProfile, NewClient, NewJob, SyncPushRequest,
};

use super::lww::{
    canonical_payload_key, compare_lww, lww_existing_won_reason, LwwDecision,
    MAX_FUTURE_CLOCK_SKEW_SECS,
};
use super::*;

fn make_change(
    table: SyncTable,
    id: &str,
    mut payload: Map<String, Value>,
    updated_at: &str,
    deleted_at: Option<&str>,
) -> SyncChange {
    payload.insert("updated_at".into(), json!(updated_at));
    payload.insert(
        "deleted_at".into(),
        deleted_at.map(|s| json!(s)).unwrap_or(Value::Null),
    );
    SyncChange {
        table,
        id: id.to_string(),
        payload,
        updated_at: updated_at.to_string(),
        deleted_at: deleted_at.map(ToOwned::to_owned),
        sync_seq: 0,
        origin_device_id: Some("device-a".into()),
    }
}

fn obj(val: Value) -> Map<String, Value> {
    match val {
        Value::Object(m) => m,
        _ => panic!("expected JSON object"),
    }
}

fn fts_count_for(db: &Database, candidate_id: &str) -> i64 {
    db.read_conn()
        .query_row(
            "SELECT COUNT(*) FROM candidate_search_fts WHERE candidate_profile_id = ?1",
            params![candidate_id],
            |r| r.get(0),
        )
        .unwrap()
}

fn fts_matches(db: &Database, query: &str) -> Vec<String> {
    let conn = db.read_conn();
    let mut stmt = conn
        .prepare("SELECT candidate_profile_id FROM candidate_search_fts WHERE candidate_search_fts MATCH ?1")
        .unwrap();
    stmt.query_map(params![query], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

#[test]
fn sync_table_columns_match_schema_sql() -> Result<()> {
    let db = Database::open_in_memory()?;
    for &table in SyncTable::ALL {
        let db_cols = {
            let conn = db.read_conn();
            Database::get_table_columns(&conn, table.as_str())?
        };
        let defined_cols: HashSet<String> = table
            .columns()
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        assert_eq!(
            db_cols,
            defined_cols,
            "Column mismatch for table {}",
            table.as_str()
        );
    }
    Ok(())
}

#[test]
fn create_update_and_soft_delete_tombstone_round_trip() -> Result<()> {
    let server = Database::open_in_memory()?;
    let desktop_a = Database::open_in_memory()?;
    let desktop_b = Database::open_in_memory()?;

    // Normalize the default candidate_sources seed timestamp across replicas
    // so opening DBs across a wall-clock second boundary cannot trigger a
    // spurious 1s CURRENT_TIMESTAMP LWW mismatch on identical seed rows.
    const SEED_TS: &str = "2020-01-01T00:00:00.000000Z";
    for db in [&server, &desktop_a, &desktop_b] {
        db.write_conn().execute(
            "UPDATE candidate_sources SET created_at = ?1, updated_at = ?1",
            params![SEED_TS],
        )?;
    }

    // Create client & child job locally on desktop A (sync_seq = 0).
    let client = desktop_a.create_client(&NewClient {
        name: "Acme Corp".into(),
        website: Some("https://acme.example".into()),
        contact_name: Some("Alice".into()),
        contact_email: Some("alice@acme.example".into()),
        contact_phone: None,
        fee_percentage: Some(15.0),
        notes: None,
    })?;
    let job = desktop_a.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Rust Engineer".into(),
        department: None,
        location: Some("Remote".into()),
        employment_type: Some(EmploymentType::FullTime),
        salary_min: None,
        salary_max: None,
        currency: Some("INR".into()),
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: Some(JobStatus::Open),
        description: Some("Build sync engine".into()),
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    let dirty = desktop_a.collect_dirty_changes(None)?;
    assert!(dirty.len() >= 2);
    assert!(desktop_a.count_pending_local_changes()? >= 2);

    // Push to server (deliberately reverse order to verify topological sorting).
    let mut reversed = dirty.clone();
    reversed.reverse();
    let push_res = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop-a".into()),
        changes: reversed,
    })?;
    assert_eq!(push_res.accepted, dirty.len());
    assert_eq!(push_res.skipped, 0);
    assert!(push_res.conflicts.is_empty());
    assert_eq!(push_res.server_seq, dirty.len() as i64);

    // Desktop B pulls everything and receives the client + job.
    let pull_b = server.pull_sync_changes(0, 100)?;
    assert!(!pull_b.has_more);
    assert_eq!(pull_b.changes.len(), dirty.len());
    let apply_b = desktop_b.apply_sync_pull(&pull_b.changes, pull_b.next_seq)?;
    assert_eq!(apply_b.applied, dirty.len());
    assert_eq!(desktop_b.get_last_pull_seq()?, pull_b.next_seq);
    assert_eq!(desktop_b.get_client(&client.id)?.unwrap().name, "Acme Corp");
    assert_eq!(desktop_b.get_job(&job.id)?.unwrap().title, "Rust Engineer");
    // Pulled rows on B are clean (sync_seq > 0).
    assert_eq!(desktop_b.count_pending_local_changes()?, 0);

    // Desktop A pulls back its own echo -> acknowledges sync_seq = 0 rows to server seq.
    let apply_a = desktop_a.apply_sync_pull(&pull_b.changes, pull_b.next_seq)?;
    assert_eq!(apply_a.applied, dirty.len());
    assert_eq!(desktop_a.count_pending_local_changes()?, 0);

    // Update client name on A with newer timestamp and push.
    let t_update =
        (Utc::now() + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let update_payload = obj(json!({
        "id": client.id,
        "name": "Acme Corporation",
        "status": "active",
    }));
    let update_change = make_change(
        SyncTable::Clients,
        &client.id,
        update_payload,
        &t_update,
        None,
    );
    let res2 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop-a".into()),
        changes: vec![update_change],
    })?;
    assert_eq!(res2.accepted, 1);
    assert_eq!(res2.server_seq, push_res.server_seq + 1);

    // Pull update to B.
    let pull_b2 = server.pull_sync_changes(pull_b.next_seq, 100)?;
    assert_eq!(pull_b2.changes.len(), 1);
    desktop_b.apply_sync_pull(&pull_b2.changes, pull_b2.next_seq)?;
    assert_eq!(
        desktop_b.get_client(&client.id)?.unwrap().name,
        "Acme Corporation"
    );

    // Soft-delete tombstone on job and push.
    let t_delete =
        (Utc::now() + Duration::seconds(20)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let delete_change = make_change(
        SyncTable::Jobs,
        &job.id,
        obj(json!({
            "id": job.id,
            "client_id": client.id,
            "title": "Rust Engineer",
        })),
        &t_delete,
        Some(&t_delete),
    );
    let res3 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop-a".into()),
        changes: vec![delete_change],
    })?;
    assert_eq!(res3.accepted, 1);

    // Pull tombstone to B and verify deleted_at is persisted.
    let pull_b3 = server.pull_sync_changes(pull_b2.next_seq, 100)?;
    assert_eq!(pull_b3.changes.len(), 1);
    assert_eq!(
        pull_b3.changes[0].deleted_at.as_deref(),
        Some(t_delete.as_str())
    );
    desktop_b.apply_sync_pull(&pull_b3.changes, pull_b3.next_seq)?;
    let stored_deleted_at: Option<String> = desktop_b.read_conn().query_row(
        "SELECT deleted_at FROM jobs WHERE id = ?1",
        params![&job.id],
        |r| r.get(0),
    )?;
    assert_eq!(stored_deleted_at.as_deref(), Some(t_delete.as_str()));

    // Verify server_seq survives even if rows were removed from table.
    let high_seq = server.get_server_seq()?;
    server
        .write_conn()
        .execute("DELETE FROM jobs WHERE id = ?1", params![&job.id])?;
    assert_eq!(server.get_server_seq()?, high_seq);
    Ok(())
}

#[test]
fn lww_conflict_resolution_and_deterministic_tie_break() -> Result<()> {
    let server = Database::open_in_memory()?;
    let id = "01950000-0000-7000-8000-000000000010";

    // Initial write at t = 10:00Z.
    let c1 = make_change(
        SyncTable::Clients,
        id,
        obj(json!({"id": id, "name": "Beta"})),
        "2026-12-24T10:00:00Z",
        None,
    );
    let r1 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("a".into()),
        changes: vec![c1],
    })?;
    assert_eq!(r1.accepted, 1);

    // Stale write (earlier UTC instant despite +05:30 offset string looking "later") must lose.
    let stale = make_change(
        SyncTable::Clients,
        id,
        obj(json!({"id": id, "name": "Stale Offset"})),
        "2026-12-24T15:29:59+05:30", // 09:59:59Z < 10:00:00Z
        None,
    );
    let r2 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("b".into()),
        changes: vec![stale],
    })?;
    assert_eq!(r2.accepted, 0);
    assert_eq!(r2.skipped, 1);
    assert_eq!(r2.conflicts.len(), 1);
    assert_eq!(r2.conflicts[0].reason, "lww_stale_timestamp");
    assert_eq!(server.get_client(id)?.unwrap().name, "Beta");

    // Equal timestamp tie-break: "Gamma" > "Beta" lexicographically -> Gamma wins.
    let existing_created_at: String = server.read_conn().query_row(
        "SELECT created_at FROM clients WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    let tie_win = make_change(
        SyncTable::Clients,
        id,
        obj(json!({
            "id": id,
            "name": "Gamma",
            "status": "active",
            "created_at": existing_created_at,
        })),
        "2026-12-24T10:00:00.000000Z",
        None,
    );
    let r3 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("b".into()),
        changes: vec![tie_win],
    })?;
    assert_eq!(r3.accepted, 1);
    assert_eq!(server.get_client(id)?.unwrap().name, "Gamma");

    // Equal timestamp tie-break in reverse: "Alpha" < "Gamma" -> rejected deterministically.
    let tie_lose = make_change(
        SyncTable::Clients,
        id,
        obj(json!({
            "id": id,
            "name": "Alpha",
            "status": "active",
            "created_at": existing_created_at,
        })),
        "2026-12-24T10:00:00Z",
        None,
    );
    let r4 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("c".into()),
        changes: vec![tie_lose],
    })?;
    assert_eq!(r4.accepted, 0);
    assert_eq!(r4.skipped, 1);
    assert_eq!(r4.conflicts[0].reason, "lww_tie_break_existing_won");
    assert_eq!(server.get_client(id)?.unwrap().name, "Gamma");

    // Equal timestamp tombstone beats live row deterministically.
    let tie_tombstone = make_change(
        SyncTable::Clients,
        id,
        obj(json!({
            "id": id,
            "name": "Alpha",
            "status": "active",
            "created_at": existing_created_at,
        })),
        "2026-12-24T10:00:00Z",
        Some("2026-12-24T10:00:00Z"),
    );
    let r5 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("d".into()),
        changes: vec![tie_tombstone.clone()],
    })?;
    assert_eq!(r5.accepted, 1);

    // Identical retry is a no-op skip with zero conflicts and no seq bump.
    let retry_seq = r5.server_seq;
    let retry = tie_tombstone;
    let r6 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("d".into()),
        changes: vec![retry],
    })?;
    assert_eq!(r6.accepted, 0);
    assert_eq!(r6.skipped, 1);
    assert!(r6.conflicts.is_empty());
    assert_eq!(r6.server_seq, retry_seq);
    Ok(())
}

#[test]
fn client_pull_preserves_newer_local_unsynced_edit() -> Result<()> {
    let client_db = Database::open_in_memory()?;
    let id = "01950000-0000-7000-8000-000000000020";

    // Local unsynced edit at 12:00Z (sync_seq = 0).
    let local_payload = obj(json!({"id": id, "name": "Local Newer"}));
    let local_change = make_change(
        SyncTable::Clients,
        id,
        local_payload,
        "2026-12-24T12:00:00Z",
        None,
    );
    let pk_vals = extract_pk_values(SyncTable::Clients, id, &local_change.payload)?;
    {
        let conn = client_db.write_conn();
        let cols =
            prepare_write_columns(SyncTable::Clients, &pk_vals, &local_change, 0, false, None);
        insert_row(&conn, SyncTable::Clients, &cols)?;
    }

    // Server sends an older version at 11:00Z with sync_seq = 7.
    let mut server_old = make_change(
        SyncTable::Clients,
        id,
        obj(json!({"id": id, "name": "Server Older"})),
        "2026-12-24T11:00:00Z",
        None,
    );
    server_old.sync_seq = 7;
    let res = client_db.apply_sync_pull(&[server_old], 7)?;
    assert_eq!(res.applied, 0);
    assert_eq!(res.skipped, 1);
    assert_eq!(res.conflicts.len(), 1);
    assert_eq!(res.conflicts[0].reason, "local_unsynced_edit_kept");
    assert_eq!(res.cursor_seq, 7);
    assert_eq!(client_db.get_client(id)?.unwrap().name, "Local Newer");

    // Still dirty locally so next push will upload it.
    let seq_after: i64 = client_db.read_conn().query_row(
        "SELECT sync_seq FROM clients WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    assert_eq!(seq_after, 0);
    Ok(())
}

#[test]
fn pull_cursor_pagination_interleaves_across_tables() -> Result<()> {
    let server = Database::open_in_memory()?;

    let cid1 = "01950000-0000-7000-8000-000000000101";
    let cid2 = "01950000-0000-7000-8000-000000000102";
    let tid1 = "01950000-0000-7000-8000-000000000201";
    let tid2 = "01950000-0000-7000-8000-000000000202";
    let cid3 = "01950000-0000-7000-8000-000000000103";

    // Push one by one to interleave sync_seq across clients and tags tables.
    for change in [
        make_change(
            SyncTable::Clients,
            cid1,
            obj(json!({"id": cid1, "name": "C1"})),
            "2026-12-24T10:00:01Z",
            None,
        ),
        make_change(
            SyncTable::Tags,
            tid1,
            obj(json!({"id": tid1, "name": "Rust"})),
            "2026-12-24T10:00:02Z",
            None,
        ),
        make_change(
            SyncTable::Clients,
            cid2,
            obj(json!({"id": cid2, "name": "C2"})),
            "2026-12-24T10:00:03Z",
            None,
        ),
        make_change(
            SyncTable::Tags,
            tid2,
            obj(json!({"id": tid2, "name": "SQLite"})),
            "2026-12-24T10:00:04Z",
            None,
        ),
        make_change(
            SyncTable::Clients,
            cid3,
            obj(json!({"id": cid3, "name": "C3"})),
            "2026-12-24T10:00:05Z",
            None,
        ),
    ] {
        server.apply_sync_push(&SyncPushRequest {
            device_id: Some("a".into()),
            changes: vec![change],
        })?;
    }

    let p1 = server.pull_sync_changes(0, 2)?;
    assert_eq!(p1.changes.len(), 2);
    assert!(p1.has_more);
    assert_eq!(p1.next_seq, 2);
    assert_eq!(p1.server_seq, 5);
    assert_eq!(p1.changes[0].sync_seq, 1);
    assert_eq!(p1.changes[1].sync_seq, 2);

    let p2 = server.pull_sync_changes(p1.next_seq, 2)?;
    assert_eq!(p2.changes.len(), 2);
    assert!(p2.has_more);
    assert_eq!(p2.next_seq, 4);
    assert_eq!(p2.changes[0].sync_seq, 3);
    assert_eq!(p2.changes[1].sync_seq, 4);

    let p3 = server.pull_sync_changes(p2.next_seq, 2)?;
    assert_eq!(p3.changes.len(), 1);
    assert!(!p3.has_more);
    assert_eq!(p3.next_seq, 5);
    assert_eq!(p3.changes[0].sync_seq, 5);

    let p4 = server.pull_sync_changes(p3.next_seq, 2)?;
    assert!(p4.changes.is_empty());
    assert!(!p4.has_more);
    assert_eq!(p4.next_seq, 5);
    Ok(())
}

#[test]
fn fts5_updates_and_tombstone_removal_for_synced_candidates() -> Result<()> {
    let server = Database::open_in_memory()?;
    let replica = Database::open_in_memory()?;

    let cand = replica.create_candidate_profile(&NewCandidateProfile {
        first_name: "Priya".into(),
        last_name: "Sharma".into(),
        email: Some("priya@example.com".into()),
        current_title: Some("Backend Architect".into()),
        tags: Some("Rust, Distributed Systems".into()),
        ..Default::default()
    })?;
    let resume = replica.add_resume(
        &cand.id,
        "priya.pdf",
        "/tmp/priya.pdf",
        Some(1234),
        Some("Built Kafka streaming pipelines with Kubernetes"),
    )?;

    // Push candidate + resume to server.
    let dirty = replica.collect_dirty_changes(None)?;
    let push = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("replica".into()),
        changes: dirty,
    })?;
    assert!(push.accepted >= 2);
    assert_eq!(fts_count_for(&server, &cand.id), 1);
    assert_eq!(fts_matches(&server, "kubernetes"), vec![cand.id.clone()]);

    // Update resume text via push and verify FTS5 reflects new text.
    let t_base = Utc::now();
    let t_resume_v2 = (t_base + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let t_cand_del = (t_base + Duration::seconds(20)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let t_resume_v3 = (t_base + Duration::seconds(30)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let resume_update = make_change(
        SyncTable::CandidateResumes,
        &resume.id,
        obj(json!({
            "id": resume.id,
            "candidate_profile_id": cand.id,
            "file_name": "priya_v2.pdf",
            "file_path": "/tmp/priya_v2.pdf",
            "raw_text": "Designed GraphQL federation and Temporal workflows",
            "parse_method": "digital",
        })),
        &t_resume_v2,
        None,
    );
    server.apply_sync_push(&SyncPushRequest {
        device_id: Some("replica".into()),
        changes: vec![resume_update],
    })?;
    assert!(fts_matches(&server, "kubernetes").is_empty());
    assert_eq!(fts_matches(&server, "temporal"), vec![cand.id.clone()]);

    // Soft-delete candidate profile tombstone -> FTS5 entry MUST be removed.
    let cand_tombstone = make_change(
        SyncTable::CandidateProfiles,
        &cand.id,
        obj(json!({
            "id": cand.id,
            "first_name": "Priya",
            "last_name": "Sharma",
            "email": "priya@example.com",
        })),
        &t_cand_del,
        Some(&t_cand_del),
    );
    server.apply_sync_push(&SyncPushRequest {
        device_id: Some("replica".into()),
        changes: vec![cand_tombstone],
    })?;
    assert_eq!(fts_count_for(&server, &cand.id), 0);
    assert!(fts_matches(&server, "temporal").is_empty());

    // A later resume update for a tombstoned candidate must NOT resurrect FTS5.
    let late_resume = make_change(
        SyncTable::CandidateResumes,
        &resume.id,
        obj(json!({
            "id": resume.id,
            "candidate_profile_id": cand.id,
            "file_name": "priya_v3.pdf",
            "file_path": "/tmp/priya_v3.pdf",
            "raw_text": "Elixir Phoenix LiveView",
            "parse_method": "digital",
        })),
        &t_resume_v3,
        None,
    );
    server.apply_sync_push(&SyncPushRequest {
        device_id: Some("replica".into()),
        changes: vec![late_resume],
    })?;
    assert_eq!(fts_count_for(&server, &cand.id), 0);
    assert!(fts_matches(&server, "elixir").is_empty());

    // Pull tombstone to a fresh third DB and verify FTS5 stays empty.
    let third = Database::open_in_memory()?;
    let pull = server.pull_sync_changes(0, 100)?;
    third.apply_sync_pull(&pull.changes, pull.next_seq)?;
    assert_eq!(fts_count_for(&third, &cand.id), 0);
    Ok(())
}

#[test]
fn client_pull_sets_has_local_zero_for_new_remote_file_rows() -> Result<()> {
    let server = Database::open_in_memory()?;
    let client_db = Database::open_in_memory()?;

    let client = server.create_client(&NewClient {
        name: "File Co".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = server.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Staff Eng".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;
    let att_id = "01950000-0000-7000-8000-000000000501";
    let t_base = Utc::now();
    let t_client = (t_base + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let t_job = (t_base + Duration::seconds(11)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let t_att = (t_base + Duration::seconds(12)).to_rfc3339_opts(SecondsFormat::Micros, true);
    server.apply_sync_push(&SyncPushRequest {
        device_id: Some("other".into()),
        changes: vec![
            make_change(
                SyncTable::Clients,
                &client.id,
                obj(json!({"id": client.id, "name": "File Co"})),
                &t_client,
                None,
            ),
            make_change(
                SyncTable::Jobs,
                &job.id,
                obj(json!({"id": job.id, "client_id": client.id, "title": "Staff Eng"})),
                &t_job,
                None,
            ),
            make_change(
                SyncTable::JobAttachments,
                att_id,
                obj(json!({
                    "id": att_id,
                    "job_id": job.id,
                    "file_name": "jd.pdf",
                    "file_path": "/remote/jd.pdf",
                    "sha256": "deadbeef",
                    "has_local": 1,
                    "has_remote": 1,
                    "pending_upload": 1,
                })),
                &t_att,
                None,
            ),
        ],
    })?;

    // Mark blob as verified on the server side directly (since push strips
    // client-supplied `has_remote` / `file_path` / `remote_verified_at`).
    server.write_conn().execute(
        "UPDATE job_attachments SET has_remote = 1, file_path = '/server/blobs/jd.pdf' WHERE id = ?1",
        params![att_id],
    )?;

    let pull = server.pull_sync_changes(0, 100)?;
    client_db.apply_sync_pull(&pull.changes, pull.next_seq)?;

    let (has_local, has_remote, pending_upload): (i64, i64, i64) =
        client_db.read_conn().query_row(
            "SELECT has_local, has_remote, pending_upload FROM job_attachments WHERE id = ?1",
            params![att_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
    assert_eq!(has_local, 0);
    assert_eq!(has_remote, 1);
    assert_eq!(pending_upload, 0);
    Ok(())
}

#[test]
fn client_pull_preserves_has_local_for_legacy_null_sha_file_rows() -> Result<()> {
    let server = Database::open_in_memory()?;
    let client_db = Database::open_in_memory()?;

    let client = client_db.create_client(&NewClient {
        name: "Legacy Co".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = client_db.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Engineer".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;
    let att_id = "01950000-0000-7000-8000-000000000502";
    client_db.write_conn().execute(
        "INSERT INTO job_attachments (id, job_id, file_name, file_path, file_size, sha256, has_local, has_remote, pending_upload, uploaded_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, 'legacy.pdf', '/local/legacy.pdf', 1234, NULL, 1, 0, 0, '2025-01-01T10:00:00Z', '2025-01-01T10:00:00Z', NULL, 0)",
        params![att_id, job.id],
    )?;

    let dirty = client_db.collect_dirty_changes(None)?;
    server.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop".into()),
        changes: dirty,
    })?;

    let pull = server.pull_sync_changes(0, 100)?;
    client_db.apply_sync_pull(&pull.changes, pull.next_seq)?;

    let (has_local, has_remote, file_path, sync_seq): (i64, i64, String, i64) =
        client_db.read_conn().query_row(
            "SELECT has_local, has_remote, file_path, sync_seq FROM job_attachments WHERE id = ?1",
            params![att_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
    assert_eq!(has_local, 1);
    assert_eq!(has_remote, 0);
    assert_eq!(file_path, "/local/legacy.pdf");
    assert!(sync_seq > 0);
    Ok(())
}

#[test]
fn server_push_preserves_remote_state_when_sha_matches() -> Result<()> {
    let server = Database::open_in_memory()?;

    let client = server.create_client(&NewClient {
        name: "Remote Co".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = server.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Backend Eng".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    let att_id = "01950000-0000-7000-8000-000000000503";
    let verified_at = "2025-01-01T10:05:00.000000Z";
    server.write_conn().execute(
        "INSERT INTO job_attachments (id, job_id, file_name, file_path, file_size, sha256, has_local, has_remote, pending_upload, remote_verified_at, uploaded_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, 'jd.pdf', '/server/blobs/jd.pdf', 1234, 'abc123sha', 1, 1, 0, ?3, '2025-01-01T10:00:00Z', '2025-01-01T10:00:00Z', NULL, 1)",
        params![att_id, job.id, verified_at],
    )?;

    // Desktop pushes a newer metadata update with stale has_remote = 0, null remote_verified_at,
    // and a local file_path for the same sha256.
    let stale_push = make_change(
        SyncTable::JobAttachments,
        att_id,
        obj(json!({
            "id": att_id,
            "job_id": job.id,
            "file_name": "jd_renamed.pdf",
            "file_path": "/desktop/local/jd.pdf",
            "file_size": 1234,
            "sha256": "abc123sha",
            "has_local": 1,
            "has_remote": 0,
            "pending_upload": 1,
            "remote_verified_at": null,
            "uploaded_at": "2025-01-01T10:00:00Z",
        })),
        "2025-01-01T11:00:00Z",
        None,
    );
    let res = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop".into()),
        changes: vec![stale_push],
    })?;
    assert_eq!(res.accepted, 1);

    let (file_name, file_path, has_remote, remote_verified_at): (
        String,
        String,
        i64,
        Option<String>,
    ) = server.read_conn().query_row(
        "SELECT file_name, file_path, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
        params![att_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    assert_eq!(file_name, "jd_renamed.pdf");
    assert_eq!(file_path, "/server/blobs/jd.pdf");
    assert_eq!(has_remote, 1);
    assert_eq!(remote_verified_at.as_deref(), Some(verified_at));
    Ok(())
}

#[test]
fn unique_constraint_collision_records_conflict_and_commits_rest() -> Result<()> {
    let server = Database::open_in_memory()?;
    let t1 = "01950000-0000-7000-8000-000000000601";
    let t2 = "01950000-0000-7000-8000-000000000602";
    let t3 = "01950000-0000-7000-8000-000000000603";

    // t1 and t2 share the same unique tags.name ("rust"); t3 is distinct ("sqlite").
    let res = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop-a".into()),
        changes: vec![
            make_change(
                SyncTable::Tags,
                t1,
                obj(json!({"id": t1, "name": "rust"})),
                "2025-01-01T10:00:01Z",
                None,
            ),
            make_change(
                SyncTable::Tags,
                t2,
                obj(json!({"id": t2, "name": "rust"})),
                "2025-01-01T10:00:02Z",
                None,
            ),
            make_change(
                SyncTable::Tags,
                t3,
                obj(json!({"id": t3, "name": "sqlite"})),
                "2025-01-01T10:00:03Z",
                None,
            ),
        ],
    })?;

    assert_eq!(res.accepted, 2);
    assert_eq!(res.skipped, 1);
    assert_eq!(res.server_seq, 2);
    assert_eq!(res.conflicts.len(), 1);
    assert_eq!(res.conflicts[0].table, SyncTable::Tags);
    assert_eq!(res.conflicts[0].id, t2);
    assert_eq!(res.conflicts[0].reason, "unique_constraint_conflict");

    let count: i64 = server
        .read_conn()
        .query_row("SELECT COUNT(*) FROM tags", [], |r| r.get(0))?;
    assert_eq!(count, 2);

    let name_t1: String =
        server
            .read_conn()
            .query_row("SELECT name FROM tags WHERE id = ?1", params![t1], |r| {
                r.get(0)
            })?;
    let name_t3: String =
        server
            .read_conn()
            .query_row("SELECT name FROM tags WHERE id = ?1", params![t3], |r| {
                r.get(0)
            })?;
    assert_eq!(name_t1, "rust");
    assert_eq!(name_t3, "sqlite");
    Ok(())
}

#[test]
fn server_push_strips_client_supplied_storage_fields_on_new_and_sha_changed_rows() -> Result<()> {
    let server = Database::open_in_memory()?;
    let client = server.create_client(&NewClient {
        name: "Security Co".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = server.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Sec Eng".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    let att_id = "01950000-0000-7000-8000-000000000701";
    let spoof_new = make_change(
        SyncTable::JobAttachments,
        att_id,
        obj(json!({
            "id": att_id,
            "job_id": job.id,
            "file_name": "spoof.pdf",
            "file_path": "/etc/passwd",
            "file_size": 100,
            "sha256": "sha_v1",
            "has_local": 1,
            "has_remote": 1,
            "pending_upload": 0,
            "remote_verified_at": "2025-01-01T09:00:00Z",
            "uploaded_at": "2025-01-01T09:00:00Z",
        })),
        "2025-01-01T09:00:00Z",
        None,
    );
    let r1 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("attacker".into()),
        changes: vec![spoof_new],
    })?;
    assert_eq!(r1.accepted, 1);

    let (fp1, hr1, rva1): (String, i64, Option<String>) = server.read_conn().query_row(
        "SELECT file_path, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
        params![att_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    assert_eq!(fp1, "");
    assert_eq!(hr1, 0);
    assert!(rva1.is_none());

    // Mark verified on server with server-controlled file_path.
    server.write_conn().execute(
        "UPDATE job_attachments SET has_remote = 1, file_path = '/server/v1.pdf', remote_verified_at = '2025-01-01T09:05:00Z' WHERE id = ?1",
        params![att_id],
    )?;

    // Push a newer row with a DIFFERENT sha256 trying to spoof has_remote/file_path/remote_verified_at.
    let spoof_sha_change = make_change(
        SyncTable::JobAttachments,
        att_id,
        obj(json!({
            "id": att_id,
            "job_id": job.id,
            "file_name": "spoof_v2.pdf",
            "file_path": "/attacker/evil.pdf",
            "file_size": 200,
            "sha256": "sha_v2",
            "has_local": 1,
            "has_remote": 1,
            "pending_upload": 0,
            "remote_verified_at": "2025-01-01T10:00:00Z",
            "uploaded_at": "2025-01-01T10:00:00Z",
        })),
        "2025-01-01T10:00:00Z",
        None,
    );
    let r2 = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("attacker".into()),
        changes: vec![spoof_sha_change],
    })?;
    assert_eq!(r2.accepted, 1);

    let (fp2, hr2, rva2): (String, i64, Option<String>) = server.read_conn().query_row(
        "SELECT file_path, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
        params![att_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    assert_eq!(fp2, "/server/v1.pdf");
    assert_eq!(hr2, 0);
    assert!(rva2.is_none());
    Ok(())
}

#[test]
fn apply_sync_push_rejects_batch_exceeding_max_push_changes() -> Result<()> {
    let server = Database::open_in_memory()?;
    let changes = (0..=MAX_PUSH_CHANGES)
        .map(|i| {
            let id = format!("01950000-0000-7000-8000-{i:012}");
            make_change(
                SyncTable::Tags,
                &id,
                obj(json!({"id": id, "name": format!("tag-{i}")})),
                "2025-01-01T00:00:00Z",
                None,
            )
        })
        .collect();
    let err = server
        .apply_sync_push(&SyncPushRequest {
            device_id: Some("bulk".into()),
            changes,
        })
        .unwrap_err();
    assert!(err.to_string().contains("maximum allowed size"));
    Ok(())
}

#[test]
fn foreign_key_constraint_conflict_caught_on_push_and_pull() -> Result<()> {
    let server = Database::open_in_memory()?;
    let client_db = Database::open_in_memory()?;
    let missing_client_id = "01950000-0000-7000-8000-999999999999";
    let orphan_job_id = "01950000-0000-7000-8000-000000000801";
    let valid_tag_id = "01950000-0000-7000-8000-000000000802";

    let orphan = make_change(
        SyncTable::Jobs,
        orphan_job_id,
        obj(json!({
            "id": orphan_job_id,
            "client_id": missing_client_id,
            "title": "Orphan Job",
        })),
        "2025-01-01T10:00:01Z",
        None,
    );
    let valid = make_change(
        SyncTable::Tags,
        valid_tag_id,
        obj(json!({"id": valid_tag_id, "name": "valid-fk-test"})),
        "2025-01-01T10:00:02Z",
        None,
    );

    let push = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("d".into()),
        changes: vec![orphan.clone(), valid.clone()],
    })?;
    assert_eq!(push.accepted, 1);
    assert_eq!(push.skipped, 1);
    assert_eq!(push.conflicts.len(), 1);
    assert_eq!(push.conflicts[0].reason, "foreign_key_constraint_conflict");
    assert_eq!(push.conflicts[0].existing_updated_at, "");

    let mut pull_orphan = orphan;
    pull_orphan.sync_seq = 10;
    let mut pull_valid = valid;
    pull_valid.sync_seq = 11;
    let pull = client_db.apply_sync_pull(&[pull_orphan, pull_valid], 11)?;
    assert_eq!(pull.applied, 1);
    assert_eq!(pull.skipped, 1);
    assert_eq!(pull.cursor_seq, 11);
    assert_eq!(pull.conflicts.len(), 1);
    assert_eq!(pull.conflicts[0].reason, "foreign_key_constraint_conflict");
    assert_eq!(pull.conflicts[0].existing_updated_at, "");
    Ok(())
}

#[test]
fn conflict_quarantine_list_retry_and_pull_override() -> Result<()> {
    let client_db = Database::open_in_memory()?;
    let tag_a = "01950000-0000-7000-8000-000000000901";
    let tag_b = "01950000-0000-7000-8000-000000000902";
    let t1 = "2025-01-01T10:00:00.000000Z";
    let t2 = "2025-01-01T10:05:00.000000Z";

    client_db.write_conn().execute(
        "INSERT INTO tags (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'rust', ?2, ?2, 0)",
        params![tag_a, t1],
    )?;
    client_db.write_conn().execute(
        "INSERT INTO tags (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'go', ?2, ?2, 0)",
        params![tag_b, t1],
    )?;

    // Concurrent edit guard: tag_b's incoming_updated_at does NOT match DB updated_at -> must NOT quarantine.
    let quarantined = client_db.quarantine_sync_conflicts(&[
        SyncConflict {
            table: SyncTable::Tags,
            id: tag_a.into(),
            incoming_updated_at: t1.into(),
            existing_updated_at: String::new(),
            reason: "unique_constraint_conflict".into(),
        },
        SyncConflict {
            table: SyncTable::Tags,
            id: tag_b.into(),
            incoming_updated_at: "2029-12-31T00:00:00.000000Z".into(),
            existing_updated_at: String::new(),
            reason: "unique_constraint_conflict".into(),
        },
    ])?;
    assert_eq!(quarantined, 1);

    let status = client_db.get_sync_status()?;
    assert_eq!(status.quarantined_conflicts, 1);

    let list = client_db.list_sync_conflicts()?;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].table, SyncTable::Tags);
    assert_eq!(list[0].record_id, tag_a);

    // Retry resets sync_seq = 0 and deletes from sync_conflicts.
    assert!(client_db.retry_sync_conflict(SyncTable::Tags, tag_a)?);
    let seq_after_retry: i64 = client_db.read_conn().query_row(
        "SELECT sync_seq FROM tags WHERE id = ?1",
        params![tag_a],
        |r| r.get(0),
    )?;
    assert_eq!(seq_after_retry, 0);
    assert_eq!(client_db.get_sync_status()?.quarantined_conflicts, 0);

    // Quarantine again, then verify authoritative pull replaces sync_seq = -1 and clears sync_conflicts.
    assert_eq!(
        client_db.quarantine_sync_conflicts(&[SyncConflict {
            table: SyncTable::Tags,
            id: tag_a.into(),
            incoming_updated_at: t1.into(),
            existing_updated_at: String::new(),
            reason: "unique_constraint_conflict".into(),
        }])?,
        1
    );
    let mut server_tag = make_change(
        SyncTable::Tags,
        tag_a,
        obj(json!({"id": tag_a, "name": "rust-lang"})),
        t2,
        None,
    );
    server_tag.sync_seq = 42;
    let pull = client_db.apply_sync_pull(&[server_tag], 42)?;
    assert_eq!(pull.applied, 1);
    assert_eq!(client_db.get_sync_status()?.quarantined_conflicts, 0);
    let (name, seq): (String, i64) = client_db.read_conn().query_row(
        "SELECT name, sync_seq FROM tags WHERE id = ?1",
        params![tag_a],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(name, "rust-lang");
    assert_eq!(seq, 42);
    Ok(())
}

#[test]
fn pipeline_stages_two_phase_parking_swaps_positions_and_preserves_untouched() -> Result<()> {
    let server = Database::open_in_memory()?;
    let replica = Database::open_in_memory()?;

    let client = server.create_client(&NewClient {
        name: "Stage Co".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = server.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Pipeline Eng".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    // Promote server's initial client/job/stages so the subsequent swap gets higher sync_seq values.
    server.promote_unsequenced_changes()?;
    let initial_pull = server.pull_sync_changes(0, 100)?;
    let init_seq = initial_pull.next_seq;
    let stages = server.list_stages_for_job(&job.id)?;
    assert!(stages.len() >= 3);
    let s0 = &stages[0];
    let s1 = &stages[1];
    let s2 = &stages[2];

    // Swap s0 <-> s1 while leaving s2 untouched.
    let t_base = Utc::now();
    let swap_ts = (t_base + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let fallback_ts = (t_base + Duration::seconds(20)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let swap_s0 = make_change(
        SyncTable::PipelineStages,
        &s0.id,
        obj(json!({
            "id": s0.id,
            "job_id": job.id,
            "name": s0.name,
            "position": s1.position,
            "stage_type": s0.stage_type,
        })),
        &swap_ts,
        None,
    );
    let swap_s1 = make_change(
        SyncTable::PipelineStages,
        &s1.id,
        obj(json!({
            "id": s1.id,
            "job_id": job.id,
            "name": s1.name,
            "position": s0.position,
            "stage_type": s1.stage_type,
        })),
        &swap_ts,
        None,
    );
    let res = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("a".into()),
        changes: vec![swap_s0, swap_s1],
    })?;
    assert_eq!(res.accepted, 2);
    assert!(res.conflicts.is_empty());

    let pos_of = |db: &Database, id: &str| -> i64 {
        db.read_conn()
            .query_row(
                "SELECT position FROM pipeline_stages WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(pos_of(&server, &s0.id), i64::from(s1.position));
    assert_eq!(pos_of(&server, &s1.id), i64::from(s0.position));
    assert_eq!(pos_of(&server, &s2.id), i64::from(s2.position));

    // Seed replica with original server state, then pull the swap via two-phase parking.
    replica.apply_sync_pull(&initial_pull.changes, initial_pull.next_seq)?;
    let pull = server.pull_sync_changes(init_seq, 100)?;
    let stage_changes: Vec<SyncChange> = pull
        .changes
        .into_iter()
        .filter(|c| c.table == SyncTable::PipelineStages)
        .collect();
    let apply = replica.apply_sync_pull(&stage_changes, pull.next_seq)?;
    assert_eq!(apply.applied, 2);
    assert!(apply.conflicts.is_empty());
    assert_eq!(pos_of(&replica, &s0.id), i64::from(s1.position));
    assert_eq!(pos_of(&replica, &s1.id), i64::from(s0.position));
    assert_eq!(pos_of(&replica, &s2.id), i64::from(s2.position));

    // Fallback test: s0 moves onto untouched s2's position (conflict!), s1 moves to a free slot.
    // Batch savepoint rolls back and row-by-row fallback applies s1 while flagging s0.
    let free_pos = 99_i64;
    let collide_s0 = make_change(
        SyncTable::PipelineStages,
        &s0.id,
        obj(json!({
            "id": s0.id,
            "job_id": job.id,
            "name": s0.name,
            "position": s2.position,
            "stage_type": s0.stage_type,
        })),
        &fallback_ts,
        None,
    );
    let free_s1 = make_change(
        SyncTable::PipelineStages,
        &s1.id,
        obj(json!({
            "id": s1.id,
            "job_id": job.id,
            "name": s1.name,
            "position": free_pos,
            "stage_type": s1.stage_type,
        })),
        &fallback_ts,
        None,
    );
    let fb = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("b".into()),
        changes: vec![collide_s0, free_s1],
    })?;
    assert_eq!(fb.accepted, 1);
    assert_eq!(fb.skipped, 1);
    assert_eq!(fb.conflicts.len(), 1);
    assert_eq!(fb.conflicts[0].id, s0.id);
    assert_eq!(fb.conflicts[0].reason, "unique_constraint_conflict");
    assert_eq!(pos_of(&server, &s1.id), free_pos);
    assert_eq!(pos_of(&server, &s2.id), i64::from(s2.position));
    Ok(())
}

#[test]
fn compare_lww_is_symmetric_and_equal_sync_seq_uses_lww_on_pull() -> Result<()> {
    let a = make_change(
        SyncTable::Clients,
        "id-1",
        obj(json!({"id": "id-1", "name": "Alpha", "notes": "n1"})),
        "2025-01-01T10:00:00Z",
        None,
    );
    let b = make_change(
        SyncTable::Clients,
        "id-1",
        obj(json!({"id": "id-1", "name": "Beta"})),
        "2025-01-01T10:00:00Z",
        None,
    );
    let ab = compare_lww(&a, &b);
    let ba = compare_lww(&b, &a);
    assert_ne!(ab, LwwDecision::Identical);
    assert_eq!(
        ab,
        match ba {
            LwwDecision::IncomingWins => LwwDecision::ExistingWins,
            LwwDecision::ExistingWins => LwwDecision::IncomingWins,
            LwwDecision::Identical => LwwDecision::Identical,
        }
    );

    let client_db = Database::open_in_memory()?;
    let cid = "01950000-0000-7000-8000-000000000950";
    client_db.write_conn().execute(
        "INSERT INTO clients (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'Zeta', '2025-01-01T10:00:00.000000Z', '2025-01-01T10:00:00.000000Z', 5)",
        params![cid],
    )?;
    let mut stale_same_seq = make_change(
        SyncTable::Clients,
        cid,
        obj(json!({"id": cid, "name": "Alpha"})),
        "2025-01-01T09:59:59.000000Z",
        None,
    );
    stale_same_seq.sync_seq = 5;
    let res = client_db.apply_sync_pull(&[stale_same_seq], 5)?;
    assert_eq!(res.applied, 0);
    assert_eq!(res.skipped, 1);
    assert_eq!(client_db.get_client(cid)?.unwrap().name, "Zeta");
    Ok(())
}

#[test]
fn json_to_sql_value_handles_u64_above_i64_max() {
    let big = json!(u64::MAX);
    match json_to_sql_value(&big) {
        SqlValue::Real(f) => assert!(f > i64::MAX as f64),
        other => panic!("expected SqlValue::Real for u64::MAX, got {other:?}"),
    }
}

#[test]
fn backfill_sources_and_emails_generates_non_null_uuidv7_ids() -> Result<()> {
    let db = Database::open_in_memory()?;
    let conn = db.write_conn();
    let cand_id = "01950000-0000-7000-8000-000000000991";
    let legacy_source = "legacy_custom_referral_source";

    conn.execute(
        "INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id, created_at, updated_at)
         VALUES (?1, 'Backfill', 'Candidate', '   ', ?2, NULL, '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z')",
        params![cand_id, legacy_source],
    )?;

    Database::backfill_sources_and_emails(&conn)?;

    let (source_id, is_default): (String, i64) = conn.query_row(
        "SELECT id, is_default FROM candidate_sources WHERE key = ?1",
        params![legacy_source],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert!(!source_id.is_empty());
    let parsed = uuid::Uuid::parse_str(&source_id)
        .expect("backfilled candidate_sources.id must be a valid UUID");
    assert_eq!(
        parsed.get_version_num(),
        7,
        "expected UUIDv7 for backfilled source id"
    );
    assert_eq!(is_default, 0);

    let (profile_source_id, profile_email): (Option<String>, Option<String>) = conn.query_row(
        "SELECT source_id, email FROM candidate_profiles WHERE id = ?1",
        params![cand_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(profile_source_id.as_deref(), Some(source_id.as_str()));
    assert_eq!(profile_email, None);
    Ok(())
}

#[test]
fn pull_sync_changes_uses_consistent_snapshot() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("snapshot_sync.db");
    let reader_db = Database::open(&db_path)?;
    let writer_db = Database::open(&db_path)?;

    // Seed an initial batch so server_seq > 0 before concurrent writes start.
    let initial_push = writer_db.apply_sync_push(&SyncPushRequest {
        device_id: Some("writer".into()),
        changes: vec![make_change(
            SyncTable::Clients,
            "01950000-0000-7000-8000-000000001000",
            obj(json!({"id": "01950000-0000-7000-8000-000000001000", "name": "Seed Client"})),
            "2025-01-01T00:00:00Z",
            None,
        )],
    })?;
    assert_eq!(initial_push.accepted, 1);

    let total_concurrent_writes = 25usize;
    let writer_handle = std::thread::spawn(move || -> Result<()> {
        for i in 1..=total_concurrent_writes {
            let id = format!("01950000-0000-7000-8000-{:012}", 1000 + i);
            writer_db.apply_sync_push(&SyncPushRequest {
                device_id: Some("writer".into()),
                changes: vec![make_change(
                    SyncTable::Clients,
                    &id,
                    obj(json!({"id": id, "name": format!("Concurrent Client {i}")})),
                    "2025-01-01T00:01:00Z",
                    None,
                )],
            })?;
        }
        Ok(())
    });

    // Pull repeatedly while writer commits concurrently; every snapshot must satisfy
    // server_seq >= max(change.sync_seq), and cursor pulls must not skip any row.
    let mut cursor = 0i64;
    let mut seen_ids = HashSet::new();
    for _ in 0..40 {
        let snap = reader_db.pull_sync_changes(cursor, 500)?;
        let max_returned = snap.changes.iter().map(|c| c.sync_seq).max().unwrap_or(0);
        assert!(
            snap.server_seq >= max_returned,
            "snapshot invariant violated: server_seq={} < max_returned={}",
            snap.server_seq,
            max_returned
        );
        for change in snap.changes {
            if change.table == SyncTable::Clients {
                seen_ids.insert(change.id);
            }
        }
        cursor = snap.next_seq;
    }

    writer_handle.join().expect("writer thread panicked")?;

    // Final pull from cursor must deliver every remaining concurrent write without gaps.
    let final_snap = reader_db.pull_sync_changes(cursor, 500)?;
    let final_max = final_snap
        .changes
        .iter()
        .map(|c| c.sync_seq)
        .max()
        .unwrap_or(0);
    assert!(final_snap.server_seq >= final_max);
    for change in final_snap.changes {
        if change.table == SyncTable::Clients {
            seen_ids.insert(change.id);
        }
    }
    assert_eq!(seen_ids.len(), total_concurrent_writes + 1);
    Ok(())
}

#[test]
fn duplicate_stage_ids_in_batch_resolve_via_lww_on_push_and_pull() -> Result<()> {
    let server = Database::open_in_memory()?;
    let replica = Database::open_in_memory()?;

    let client = server.create_client(&NewClient {
        name: "Dedup Co".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = server.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Dedup Eng".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    server.promote_unsequenced_changes()?;
    let init_pull = server.pull_sync_changes(0, 100)?;
    replica.apply_sync_pull(&init_pull.changes, init_pull.next_seq)?;

    let stages = server.list_stages_for_job(&job.id)?;
    let s0 = &stages[0];

    // Two entries for the same stage id in one push batch (older arrives after newer).
    let t_base = Utc::now();
    let ts_older = (t_base + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let ts_newer = (t_base + Duration::seconds(20)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let ts_fresh_v1 = (t_base + Duration::seconds(30)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let ts_fresh_v2 = (t_base + Duration::seconds(40)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let newer = make_change(
        SyncTable::PipelineStages,
        &s0.id,
        obj(json!({
            "id": s0.id,
            "job_id": job.id,
            "name": "Newer Name",
            "position": s0.position,
            "stage_type": s0.stage_type,
        })),
        &ts_newer,
        None,
    );
    let older = make_change(
        SyncTable::PipelineStages,
        &s0.id,
        obj(json!({
            "id": s0.id,
            "job_id": job.id,
            "name": "Older Name",
            "position": s0.position,
            "stage_type": s0.stage_type,
        })),
        &ts_older,
        None,
    );

    let push_res = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("dev-1".into()),
        changes: vec![newer.clone(), older.clone()],
    })?;
    assert_eq!(push_res.accepted, 1);
    assert_eq!(push_res.skipped, 1);
    assert_eq!(push_res.conflicts.len(), 1);
    assert_eq!(push_res.conflicts[0].reason, "lww_stale_timestamp");

    let name_on_server: String = server.read_conn().query_row(
        "SELECT name FROM pipeline_stages WHERE id = ?1",
        params![&s0.id],
        |r| r.get(0),
    )?;
    assert_eq!(name_on_server, "Newer Name");

    // Same test for pull: duplicate id with same sync_seq resolves via LWW.
    let mut pull_newer = newer;
    pull_newer.sync_seq = init_pull.next_seq + 10;
    let mut pull_older = older;
    pull_older.sync_seq = init_pull.next_seq + 10;
    let pull_res = replica.apply_sync_pull(&[pull_newer, pull_older], init_pull.next_seq + 10)?;
    assert_eq!(pull_res.applied, 1);
    assert_eq!(pull_res.skipped, 1);
    assert_eq!(pull_res.conflicts.len(), 1);
    let name_on_replica: String = replica.read_conn().query_row(
        "SELECT name FROM pipeline_stages WHERE id = ?1",
        params![&s0.id],
        |r| r.get(0),
    )?;
    assert_eq!(name_on_replica, "Newer Name");

    // Duplicate brand-new stage id in one batch must not trigger PK collision.
    let new_stage_id = "01950000-0000-7000-8000-000000009901";
    let new_v1 = make_change(
        SyncTable::PipelineStages,
        new_stage_id,
        obj(json!({
            "id": new_stage_id,
            "job_id": job.id,
            "name": "Fresh v1",
            "position": 50,
            "stage_type": "screening",
        })),
        &ts_fresh_v1,
        None,
    );
    let new_v2 = make_change(
        SyncTable::PipelineStages,
        new_stage_id,
        obj(json!({
            "id": new_stage_id,
            "job_id": job.id,
            "name": "Fresh v2",
            "position": 50,
            "stage_type": "screening",
        })),
        &ts_fresh_v2,
        None,
    );
    let new_push = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("dev-1".into()),
        changes: vec![new_v1, new_v2],
    })?;
    assert_eq!(new_push.accepted, 1);
    assert_eq!(new_push.skipped, 1);
    let fresh_name: String = server.read_conn().query_row(
        "SELECT name FROM pipeline_stages WHERE id = ?1",
        params![new_stage_id],
        |r| r.get(0),
    )?;
    assert_eq!(fresh_name, "Fresh v2");
    Ok(())
}

#[test]
fn stage_parking_fallback_isolates_collision_and_preserves_valid_swap() -> Result<()> {
    let server = Database::open_in_memory()?;
    let replica = Database::open_in_memory()?;

    let client = server.create_client(&NewClient {
        name: "Swap Isolate Co".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = server.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Swap Eng".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    server.promote_unsequenced_changes()?;
    let init_pull = server.pull_sync_changes(0, 100)?;
    replica.apply_sync_pull(&init_pull.changes, init_pull.next_seq)?;

    let stages = server.list_stages_for_job(&job.id)?;
    assert!(stages.len() >= 4);
    let s0 = &stages[0];
    let s1 = &stages[1];
    let s2 = &stages[2];
    let s3 = &stages[3];

    // Valid swap s0 <-> s1, plus unrelated s2 colliding onto untouched s3's position.
    let ts = (Utc::now() + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let swap_s0 = make_change(
        SyncTable::PipelineStages,
        &s0.id,
        obj(json!({
            "id": s0.id,
            "job_id": job.id,
            "name": s0.name,
            "position": s1.position,
            "stage_type": s0.stage_type,
        })),
        &ts,
        None,
    );
    let swap_s1 = make_change(
        SyncTable::PipelineStages,
        &s1.id,
        obj(json!({
            "id": s1.id,
            "job_id": job.id,
            "name": s1.name,
            "position": s0.position,
            "stage_type": s1.stage_type,
        })),
        &ts,
        None,
    );
    let collide_s2 = make_change(
        SyncTable::PipelineStages,
        &s2.id,
        obj(json!({
            "id": s2.id,
            "job_id": job.id,
            "name": s2.name,
            "position": s3.position,
            "stage_type": s2.stage_type,
        })),
        &ts,
        None,
    );

    let push_res = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("dev-a".into()),
        changes: vec![swap_s0.clone(), swap_s1.clone(), collide_s2.clone()],
    })?;
    assert_eq!(push_res.accepted, 2);
    assert_eq!(push_res.skipped, 1);
    assert_eq!(push_res.conflicts.len(), 1);
    assert_eq!(push_res.conflicts[0].id, s2.id);
    assert_eq!(push_res.conflicts[0].reason, "unique_constraint_conflict");

    let pos_of = |db: &Database, id: &str| -> i64 {
        db.read_conn()
            .query_row(
                "SELECT position FROM pipeline_stages WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(pos_of(&server, &s0.id), i64::from(s1.position));
    assert_eq!(pos_of(&server, &s1.id), i64::from(s0.position));
    assert_eq!(pos_of(&server, &s2.id), i64::from(s2.position));
    assert_eq!(pos_of(&server, &s3.id), i64::from(s3.position));

    // Same scenario on pull.
    let mut pull_s0 = swap_s0;
    let mut pull_s1 = swap_s1;
    let mut pull_s2 = collide_s2;
    pull_s0.sync_seq = init_pull.next_seq + 1;
    pull_s1.sync_seq = init_pull.next_seq + 2;
    pull_s2.sync_seq = init_pull.next_seq + 3;
    let pull_res = replica.apply_sync_pull(&[pull_s0, pull_s1, pull_s2], init_pull.next_seq + 3)?;
    assert_eq!(pull_res.applied, 2);
    assert_eq!(pull_res.skipped, 1);
    assert_eq!(pull_res.conflicts.len(), 1);
    assert_eq!(pull_res.conflicts[0].id, s2.id);
    assert_eq!(pull_res.conflicts[0].reason, "unique_constraint_conflict");
    assert_eq!(pos_of(&replica, &s0.id), i64::from(s1.position));
    assert_eq!(pos_of(&replica, &s1.id), i64::from(s0.position));
    assert_eq!(pos_of(&replica, &s2.id), i64::from(s2.position));
    assert_eq!(pos_of(&replica, &s3.id), i64::from(s3.position));
    Ok(())
}

#[test]
fn local_edits_and_deletes_clear_stale_sync_conflicts() -> Result<()> {
    let db = Database::open_in_memory()?;
    let client = db.create_client(&NewClient {
        name: "Conflict Co".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = db.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Conflict Job".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;

    let client_updated_at: String = db.read_conn().query_row(
        "SELECT updated_at FROM clients WHERE id = ?1",
        params![&client.id],
        |r| r.get(0),
    )?;
    let job_updated_at: String = db.read_conn().query_row(
        "SELECT updated_at FROM jobs WHERE id = ?1",
        params![&job.id],
        |r| r.get(0),
    )?;

    let q = db.quarantine_sync_conflicts(&[
        SyncConflict {
            table: SyncTable::Clients,
            id: client.id.clone(),
            incoming_updated_at: client_updated_at,
            existing_updated_at: String::new(),
            reason: "unique_constraint_conflict".into(),
        },
        SyncConflict {
            table: SyncTable::Jobs,
            id: job.id.clone(),
            incoming_updated_at: job_updated_at,
            existing_updated_at: String::new(),
            reason: "foreign_key_constraint_conflict".into(),
        },
    ])?;
    assert_eq!(q, 2);
    assert_eq!(db.get_sync_status()?.quarantined_conflicts, 2);

    // Local update on client clears client's conflict entry.
    db.update_client(
        &client.id,
        &crate::models::UpdateClient {
            name: "Conflict Co Updated".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
            status: None,
        },
    )?;
    assert_eq!(db.get_sync_status()?.quarantined_conflicts, 1);

    // Cascade delete on client clears child job's conflict entry.
    db.delete_client(&client.id)?;
    assert_eq!(db.get_sync_status()?.quarantined_conflicts, 0);
    Ok(())
}

#[test]
fn origin_device_id_persists_across_push_pull_and_round_trips() -> Result<()> {
    let server = Database::open_in_memory()?;
    let replica = Database::open_in_memory()?;

    let cid = "01950000-0000-7000-8000-000000007701";
    let alias = "k8s-origin-test";
    let mut c_change = make_change(
        SyncTable::Clients,
        cid,
        obj(json!({"id": cid, "name": "Origin Corp"})),
        "2025-01-01T10:00:00Z",
        None,
    );
    c_change.origin_device_id = None; // should fall back to request.device_id

    let mut alias_change = make_change(
        SyncTable::SkillAliases,
        alias,
        obj(json!({
            "surface_form": alias,
            "canonical_name": "Kubernetes",
            "category": "hard_skill",
        })),
        "2025-01-01T10:00:01Z",
        None,
    );
    alias_change.origin_device_id = Some("laptop-b".into());

    let push = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop-a".into()),
        changes: vec![c_change, alias_change],
    })?;
    assert_eq!(push.accepted, 2);

    let pull = server.pull_sync_changes(0, 100)?;
    assert_eq!(pull.changes.len(), 2);
    let pulled_client = pull.changes.iter().find(|c| c.id == cid).unwrap();
    let pulled_alias = pull.changes.iter().find(|c| c.id == alias).unwrap();
    assert_eq!(pulled_client.origin_device_id.as_deref(), Some("desktop-a"));
    assert_eq!(pulled_alias.origin_device_id.as_deref(), Some("laptop-b"));

    // Pull into replica and verify origin_device_id persists locally too.
    replica.apply_sync_pull(&pull.changes, pull.next_seq)?;
    let replica_pull = replica.pull_sync_changes(0, 100)?;
    let rep_client = replica_pull.changes.iter().find(|c| c.id == cid).unwrap();
    let rep_alias = replica_pull.changes.iter().find(|c| c.id == alias).unwrap();
    assert_eq!(rep_client.origin_device_id.as_deref(), Some("desktop-a"));
    assert_eq!(rep_alias.origin_device_id.as_deref(), Some("laptop-b"));

    // Verify candidate_tags composite PK origin round-trip.
    let cand_id = "01950000-0000-7000-8000-000000007702";
    let tag_id = "01950000-0000-7000-8000-000000007703";
    let ct_id = format!("{cand_id}:{tag_id}");
    server.apply_sync_push(&SyncPushRequest {
        device_id: Some("mobile-c".into()),
        changes: vec![
            make_change(
                SyncTable::CandidateProfiles,
                cand_id,
                obj(json!({"id": cand_id, "first_name": "Origin", "last_name": "User"})),
                "2025-01-01T10:00:02Z",
                None,
            ),
            make_change(
                SyncTable::Tags,
                tag_id,
                obj(json!({"id": tag_id, "name": "origin-tag"})),
                "2025-01-01T10:00:02Z",
                None,
            ),
            SyncChange {
                table: SyncTable::CandidateTags,
                id: ct_id.clone(),
                payload: obj(json!({
                    "candidate_profile_id": cand_id,
                    "tag_id": tag_id,
                    "updated_at": "2025-01-01T10:00:03Z",
                    "deleted_at": null,
                })),
                updated_at: "2025-01-01T10:00:03Z".into(),
                deleted_at: None,
                sync_seq: 0,
                origin_device_id: Some("mobile-c".into()),
            },
        ],
    })?;
    let pull2 = server.pull_sync_changes(pull.next_seq, 100)?;
    let pulled_ct = pull2.changes.iter().find(|c| c.id == ct_id).unwrap();
    assert_eq!(pulled_ct.origin_device_id.as_deref(), Some("mobile-c"));
    Ok(())
}

#[test]
fn compare_lww_valid_timestamp_beats_malformed_timestamp() {
    let valid = make_change(
        SyncTable::Tags,
        "01950000-0000-7000-8000-000000008801",
        obj(json!({"id": "01950000-0000-7000-8000-000000008801", "name": "valid"})),
        "2026-01-01T00:00:00Z",
        None,
    );
    let malformed = make_change(
        SyncTable::Tags,
        "01950000-0000-7000-8000-000000008801",
        obj(json!({"id": "01950000-0000-7000-8000-000000008801", "name": "bad"})),
        "zzzz-not-a-timestamp",
        None,
    );
    assert!(matches!(
        compare_lww(&malformed, &valid),
        LwwDecision::ExistingWins
    ));
    assert!(matches!(
        compare_lww(&valid, &malformed),
        LwwDecision::IncomingWins
    ));
    assert_eq!(
        lww_existing_won_reason(&malformed, &valid),
        "lww_invalid_timestamp"
    );
}

#[test]
fn compare_lww_bounds_far_future_clock_skew_symmetrically() -> Result<()> {
    let now = parse_sync_timestamp("2026-12-27T12:00:00Z").unwrap();
    let id = "01950000-0000-7000-8000-000000008810";
    let fmt = |dt: DateTime<Utc>| dt.to_rfc3339_opts(SecondsFormat::Micros, true);

    let normal = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "normal"})),
        &fmt(now),
        None,
    );
    let within_skew = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "within-skew"})),
        &fmt(now + Duration::seconds(MAX_FUTURE_CLOCK_SKEW_SECS)),
        None,
    );
    let just_over_skew = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "just-over-skew"})),
        &fmt(now + Duration::seconds(MAX_FUTURE_CLOCK_SKEW_SECS + 1)),
        None,
    );
    let far_future_a = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "future-a"})),
        &fmt(now + Duration::days(365)),
        None,
    );
    let far_future_b = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "future-b"})),
        &fmt(now + Duration::days(400)),
        None,
    );
    let malformed = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "malformed"})),
        "not-a-timestamp",
        None,
    );

    // 1. compare_lww is purely instant-ordered and wall-clock-independent.
    assert_eq!(
        compare_lww(&far_future_a, &normal),
        LwwDecision::IncomingWins
    );
    assert_eq!(
        compare_lww(&normal, &far_future_a),
        LwwDecision::ExistingWins
    );
    assert_eq!(
        lww_existing_won_reason(&normal, &far_future_a),
        "lww_stale_timestamp"
    );
    assert_eq!(
        compare_lww(&just_over_skew, &normal),
        LwwDecision::IncomingWins
    );
    assert_eq!(
        compare_lww(&normal, &just_over_skew),
        LwwDecision::ExistingWins
    );
    assert_eq!(
        lww_existing_won_reason(&normal, &just_over_skew),
        "lww_stale_timestamp"
    );

    // 2. Small acceptable future skew still wins normally and symmetrically.
    assert_eq!(
        compare_lww(&within_skew, &normal),
        LwwDecision::IncomingWins
    );
    assert_eq!(
        compare_lww(&normal, &within_skew),
        LwwDecision::ExistingWins
    );
    assert_eq!(
        lww_existing_won_reason(&normal, &within_skew),
        "lww_stale_timestamp"
    );

    // 3. Both far-future ordered deterministically and symmetrically.
    assert_eq!(
        compare_lww(&far_future_b, &far_future_a),
        LwwDecision::IncomingWins
    );
    assert_eq!(
        compare_lww(&far_future_a, &far_future_b),
        LwwDecision::ExistingWins
    );
    assert_eq!(
        lww_existing_won_reason(&far_future_a, &far_future_b),
        "lww_stale_timestamp"
    );
    let far_future_a_alt = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "future-z"})),
        &fmt(now + Duration::days(365)),
        None,
    );
    assert_eq!(
        compare_lww(&far_future_a, &far_future_a_alt),
        LwwDecision::ExistingWins
    );
    assert_eq!(
        compare_lww(&far_future_a_alt, &far_future_a),
        LwwDecision::IncomingWins
    );
    assert_eq!(
        lww_existing_won_reason(&far_future_a, &far_future_a_alt),
        "lww_tie_break_existing_won"
    );

    // 4. Valid RFC 3339 always beats malformed timestamp symmetrically.
    assert_eq!(
        compare_lww(&far_future_a, &malformed),
        LwwDecision::IncomingWins
    );
    assert_eq!(
        compare_lww(&malformed, &far_future_a),
        LwwDecision::ExistingWins
    );
    assert_eq!(
        lww_existing_won_reason(&malformed, &far_future_a),
        "lww_invalid_timestamp"
    );

    // 5. End-to-end push rejects far-future incoming with lww_future_clock_skew.
    let server = Database::open_in_memory()?;
    let seed_ts = fmt(Utc::now());
    let seed = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "safe"})),
        &seed_ts,
        None,
    );
    let skewed_ts = fmt(Utc::now() + Duration::days(365));
    let skewed = make_change(
        SyncTable::Tags,
        id,
        obj(json!({"id": id, "name": "skewed"})),
        &skewed_ts,
        None,
    );
    assert_eq!(
        server
            .apply_sync_push(&SyncPushRequest {
                device_id: Some("dev-a".into()),
                changes: vec![seed],
            })?
            .accepted,
        1
    );
    let rejected = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("dev-b".into()),
        changes: vec![skewed.clone()],
    })?;
    assert_eq!(rejected.accepted, 0);
    assert_eq!(rejected.skipped, 1);
    assert_eq!(rejected.conflicts.len(), 1);
    assert_eq!(rejected.conflicts[0].reason, "lww_future_clock_skew");

    // 6. Client pull MUST accept a far-future server-accepted row.
    let client = Database::open_in_memory()?;
    let mut pull_row = skewed;
    pull_row.sync_seq = 1;
    let pulled = client.apply_sync_pull(&[pull_row], 1)?;
    assert_eq!(pulled.applied, 1);
    assert_eq!(pulled.skipped, 0);
    assert!(pulled.conflicts.is_empty());
    Ok(())
}

#[test]
fn sync_push_normalizes_candidate_email() -> Result<()> {
    let server = Database::open_in_memory()?;
    let id1 = "01950000-0000-7000-8000-000000008802";
    let id2 = "01950000-0000-7000-8000-000000008803";
    let id3 = "01950000-0000-7000-8000-000000008804";

    let res = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("dev-1".into()),
        changes: vec![
            make_change(
                SyncTable::CandidateProfiles,
                id1,
                obj(json!({"id": id1, "first_name": "A", "last_name": "B", "email": ""})),
                "2025-01-01T10:00:00Z",
                None,
            ),
            make_change(
                SyncTable::CandidateProfiles,
                id2,
                obj(json!({"id": id2, "first_name": "C", "last_name": "D", "email": "   "})),
                "2025-01-01T10:00:00Z",
                None,
            ),
            make_change(
                SyncTable::CandidateProfiles,
                id3,
                obj(json!({"id": id3, "first_name": "E", "last_name": "F", "email": "  Alice@Example.COM "})),
                "2025-01-01T10:00:00Z",
                None,
            ),
        ],
    })?;
    assert_eq!(res.accepted, 3);
    assert!(res.conflicts.is_empty());

    let pull = server.pull_sync_changes(0, 100)?;
    let c1 = pull.changes.iter().find(|c| c.id == id1).unwrap();
    let c2 = pull.changes.iter().find(|c| c.id == id2).unwrap();
    let c3 = pull.changes.iter().find(|c| c.id == id3).unwrap();
    assert_eq!(c1.payload.get("email"), Some(&Value::Null));
    assert_eq!(c2.payload.get("email"), Some(&Value::Null));
    assert_eq!(
        c3.payload.get("email").and_then(Value::as_str),
        Some("alice@example.com")
    );
    Ok(())
}

#[test]
fn natural_key_collision_populates_existing_updated_at() -> Result<()> {
    let server = Database::open_in_memory()?;
    let t_existing = "2025-01-01T10:00:00.000000Z";
    let t_incoming = "2025-01-01T11:00:00.000000Z";

    let tag_a = "01950000-0000-7000-8000-000000009101";
    let tag_b = "01950000-0000-7000-8000-000000009102";
    let src_a = "01950000-0000-7000-8000-000000009103";
    let src_b = "01950000-0000-7000-8000-000000009104";
    let cand_a = "01950000-0000-7000-8000-000000009105";
    let cand_b = "01950000-0000-7000-8000-000000009106";

    let seed = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("dev-a".into()),
        changes: vec![
            make_change(
                SyncTable::Tags,
                tag_a,
                obj(json!({"id": tag_a, "name": "Rust"})),
                t_existing,
                None,
            ),
            make_change(
                SyncTable::CandidateSources,
                src_a,
                obj(json!({"id": src_a, "key": "agency_x", "label": "Agency X", "is_default": 0})),
                t_existing,
                None,
            ),
            make_change(
                SyncTable::CandidateProfiles,
                cand_a,
                obj(json!({"id": cand_a, "first_name": "Ada", "last_name": "Lovelace", "email": "ada@example.com"})),
                t_existing,
                None,
            ),
        ],
    })?;
    assert_eq!(seed.accepted, 3);
    assert!(seed.conflicts.is_empty());

    let dup = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("dev-b".into()),
        changes: vec![
            make_change(
                SyncTable::Tags,
                tag_b,
                obj(json!({"id": tag_b, "name": "rust"})),
                t_incoming,
                None,
            ),
            make_change(
                SyncTable::CandidateSources,
                src_b,
                obj(json!({"id": src_b, "key": "agency_x", "label": "Agency X Duplicate", "is_default": 0})),
                t_incoming,
                None,
            ),
            make_change(
                SyncTable::CandidateProfiles,
                cand_b,
                obj(json!({"id": cand_b, "first_name": "Ada", "last_name": "Dup", "email": " ADA@Example.com "})),
                t_incoming,
                None,
            ),
        ],
    })?;
    assert_eq!(dup.accepted, 0);
    assert_eq!(dup.skipped, 3);
    assert_eq!(dup.conflicts.len(), 3);
    for c in &dup.conflicts {
        assert_eq!(c.reason, "unique_constraint_conflict");
        assert_eq!(c.existing_updated_at, t_existing);
        assert_eq!(c.incoming_updated_at, t_incoming);
    }
    Ok(())
}

#[test]
fn pull_sync_changes_two_phase_handles_chunks_composite_text_pks_and_origins() -> Result<()> {
    let server = Database::open_in_memory()?;
    let ts = "2025-01-01T12:00:00.000000Z";
    let mut changes = Vec::with_capacity(508);

    for i in 0..505_usize {
        let id = format!("01950000-0000-7000-8000-00000001{:04}", i);
        changes.push(make_change(
            SyncTable::Tags,
            &id,
            obj(json!({"id": id, "name": format!("tag-{i}")})),
            ts,
            None,
        ));
    }

    let tag_id = "01950000-0000-7000-8000-000000010000";
    let cand_id = "01950000-0000-7000-8000-000000020001";
    changes.push(make_change(
        SyncTable::CandidateProfiles,
        cand_id,
        obj(json!({"id": cand_id, "first_name": "Grace", "last_name": "Hopper"})),
        ts,
        None,
    ));
    changes.push(make_change(
        SyncTable::CandidateTags,
        &format!("{cand_id}:{tag_id}"),
        obj(json!({"candidate_profile_id": cand_id, "tag_id": tag_id})),
        ts,
        None,
    ));
    changes.push(make_change(
        SyncTable::SkillAliases,
        "k8s",
        obj(json!({"surface_form": "k8s", "canonical_name": "Kubernetes", "category": "devops"})),
        ts,
        None,
    ));
    for c in &mut changes {
        c.origin_device_id = None;
    }

    let push = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("origin-dev-42".into()),
        changes,
    })?;
    assert_eq!(push.accepted, 508);
    assert!(push.conflicts.is_empty());

    let page1 = server.pull_sync_changes(0, 506)?;
    assert_eq!(page1.changes.len(), 506);
    assert!(page1.has_more);
    assert_eq!(page1.server_seq, push.server_seq);
    assert!(page1
        .changes
        .iter()
        .any(|c| c.table == SyncTable::SkillAliases && c.id == "k8s"));
    assert!(page1
        .changes
        .iter()
        .all(|c| c.origin_device_id.as_deref() == Some("origin-dev-42")));

    let page2 = server.pull_sync_changes(page1.next_seq, 506)?;
    assert_eq!(page2.changes.len(), 2);
    assert!(!page2.has_more);
    assert_eq!(page2.next_seq, push.server_seq);
    assert!(page2
        .changes
        .iter()
        .any(|c| c.table == SyncTable::CandidateProfiles && c.id == cand_id));
    assert!(page2
        .changes
        .iter()
        .any(|c| c.table == SyncTable::CandidateTags && c.id == format!("{cand_id}:{tag_id}")));
    assert!(page2
        .changes
        .iter()
        .all(|c| c.origin_device_id.as_deref() == Some("origin-dev-42")));
    Ok(())
}

#[test]
fn sparse_update_omitting_sha256_preserves_blob_metadata() -> Result<()> {
    let db = Database::open_in_memory()?;
    let client = db.create_client(&NewClient {
        name: "Sparse Corp".into(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = db.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Systems Eng".into(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    })?;
    let cand = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Ada".into(),
        last_name: "Lovelace".into(),
        email: Some("ada-sparse@example.com".into()),
        ..Default::default()
    })?;

    let att_id = "01950000-0000-7000-8000-000000020101";
    let res_id = "01950000-0000-7000-8000-000000020102";
    let verified_at = "2025-01-01T10:05:00.000000Z";
    db.write_conn().execute(
        "INSERT INTO job_attachments (id, job_id, file_name, file_path, file_size, sha256, has_local, has_remote, pending_upload, remote_verified_at, uploaded_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, 'jd.pdf', '/store/jd.pdf', 1234, 'sha_att_1', 1, 1, 1, ?3, '2025-01-01T10:00:00Z', '2025-01-01T10:00:00Z', NULL, 1)",
        params![att_id, job.id, verified_at],
    )?;
    db.write_conn().execute(
        "INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, sha256, has_local, has_remote, pending_upload, remote_verified_at, uploaded_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, 'cv.pdf', '/store/cv.pdf', 5678, 'rust', 'digital', 'sha_res_1', 1, 1, 1, ?3, '2025-01-01T10:00:00Z', '2025-01-01T10:00:00Z', NULL, 2)",
        params![res_id, cand.id, verified_at],
    )?;

    // 1. Server push omitting `sha256` must preserve has_remote / remote_verified_at / file_path.
    let sparse_push = vec![
        make_change(
            SyncTable::JobAttachments,
            att_id,
            obj(json!({
                "id": att_id,
                "job_id": job.id,
                "file_name": "jd_v2.pdf",
                "file_path": "/client/jd.pdf",
                "has_remote": 0,
                "remote_verified_at": null,
            })),
            "2025-01-01T11:00:00Z",
            None,
        ),
        make_change(
            SyncTable::CandidateResumes,
            res_id,
            obj(json!({
                "id": res_id,
                "candidate_profile_id": cand.id,
                "file_name": "cv_v2.pdf",
                "file_path": "/client/cv.pdf",
                "has_remote": 0,
                "remote_verified_at": null,
            })),
            "2025-01-01T11:00:00Z",
            None,
        ),
    ];
    let push_res = db.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop".into()),
        changes: sparse_push,
    })?;
    assert_eq!(push_res.accepted, 2);

    let att_after_push: (String, String, Option<String>, i64, Option<String>) = db.read_conn().query_row(
        "SELECT file_name, file_path, sha256, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
        params![att_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    assert_eq!(att_after_push.0, "jd_v2.pdf");
    assert_eq!(att_after_push.1, "/store/jd.pdf");
    assert_eq!(att_after_push.2.as_deref(), Some("sha_att_1"));
    assert_eq!(att_after_push.3, 1);
    assert_eq!(att_after_push.4.as_deref(), Some(verified_at));

    let res_after_push: (String, String, Option<String>, i64, Option<String>) = db.read_conn().query_row(
        "SELECT file_name, file_path, sha256, has_remote, remote_verified_at FROM candidate_resumes WHERE id = ?1",
        params![res_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    assert_eq!(res_after_push.0, "cv_v2.pdf");
    assert_eq!(res_after_push.1, "/store/cv.pdf");
    assert_eq!(res_after_push.2.as_deref(), Some("sha_res_1"));
    assert_eq!(res_after_push.3, 1);
    assert_eq!(res_after_push.4.as_deref(), Some(verified_at));

    // 2. Client pull omitting `sha256` must preserve has_local / pending_upload / has_remote / remote_verified_at / file_path.
    let mut att_pull = make_change(
        SyncTable::JobAttachments,
        att_id,
        obj(json!({
            "id": att_id,
            "job_id": job.id,
            "file_name": "jd_v3.pdf",
            "file_path": "/remote/jd.pdf",
        })),
        "2025-01-01T12:00:00Z",
        None,
    );
    att_pull.sync_seq = push_res.server_seq + 1;
    let mut res_pull = make_change(
        SyncTable::CandidateResumes,
        res_id,
        obj(json!({
            "id": res_id,
            "candidate_profile_id": cand.id,
            "file_name": "cv_v3.pdf",
            "file_path": "/remote/cv.pdf",
        })),
        "2025-01-01T12:00:00Z",
        None,
    );
    res_pull.sync_seq = push_res.server_seq + 2;
    db.apply_sync_pull(&[att_pull, res_pull], push_res.server_seq + 2)?;

    let att_after_pull: (String, String, Option<String>, i64, i64, i64, Option<String>) = db.read_conn().query_row(
        "SELECT file_name, file_path, sha256, has_local, pending_upload, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
        params![att_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
    )?;
    assert_eq!(att_after_pull.0, "jd_v3.pdf");
    assert_eq!(att_after_pull.1, "/store/jd.pdf");
    assert_eq!(att_after_pull.2.as_deref(), Some("sha_att_1"));
    assert_eq!(att_after_pull.3, 1);
    assert_eq!(att_after_pull.4, 1);
    assert_eq!(att_after_pull.5, 1);
    assert_eq!(att_after_pull.6.as_deref(), Some(verified_at));

    let res_after_pull: (String, String, Option<String>, i64, i64, i64, Option<String>) = db.read_conn().query_row(
        "SELECT file_name, file_path, sha256, has_local, pending_upload, has_remote, remote_verified_at FROM candidate_resumes WHERE id = ?1",
        params![res_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
    )?;
    assert_eq!(res_after_pull.0, "cv_v3.pdf");
    assert_eq!(res_after_pull.1, "/store/cv.pdf");
    assert_eq!(res_after_pull.2.as_deref(), Some("sha_res_1"));
    assert_eq!(res_after_pull.3, 1);
    assert_eq!(res_after_pull.4, 1);
    assert_eq!(res_after_pull.5, 1);
    assert_eq!(res_after_pull.6.as_deref(), Some(verified_at));

    // 3. Explicit `"sha256": null` on a row with non-null sha256 must NOT be treated as sparse/same.
    let explicit_null_push = make_change(
        SyncTable::JobAttachments,
        att_id,
        obj(json!({
            "id": att_id,
            "job_id": job.id,
            "file_name": "jd_cleared.pdf",
            "sha256": null,
        })),
        "2025-01-01T13:00:00Z",
        None,
    );
    let null_push_res = db.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop".into()),
        changes: vec![explicit_null_push],
    })?;
    assert_eq!(null_push_res.accepted, 1);
    let (hr, rva): (i64, Option<String>) = db.read_conn().query_row(
        "SELECT has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
        params![att_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(hr, 0);
    assert!(rva.is_none());

    let mut explicit_null_pull = make_change(
        SyncTable::CandidateResumes,
        res_id,
        obj(json!({
            "id": res_id,
            "candidate_profile_id": cand.id,
            "file_name": "cv_cleared.pdf",
            "sha256": null,
        })),
        "2025-01-01T13:00:00Z",
        None,
    );
    let next_pull_seq = push_res.server_seq + 3;
    explicit_null_pull.sync_seq = next_pull_seq;
    db.apply_sync_pull(&[explicit_null_pull], next_pull_seq)?;
    let (hl, pu): (i64, i64) = db.read_conn().query_row(
        "SELECT has_local, pending_upload FROM candidate_resumes WHERE id = ?1",
        params![res_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(hl, 0);
    assert_eq!(pu, 0);
    Ok(())
}

#[test]
fn pull_conflict_persists_and_replays_after_parent_arrives() -> Result<()> {
    let client_db = Database::open_in_memory()?;
    let parent_client_id = "01950000-0000-7000-8000-000000030001";
    let job_id = "01950000-0000-7000-8000-000000030002";
    let ts = "2025-01-02T10:00:00.000000Z";

    // Page 1 delivers child job before its parent client.
    let mut child_job = make_change(
        SyncTable::Jobs,
        job_id,
        obj(json!({
            "id": job_id,
            "client_id": parent_client_id,
            "title": "Out-of-order Job",
        })),
        ts,
        None,
    );
    child_job.sync_seq = 10;

    let p1 = client_db.apply_sync_pull(&[child_job], 10)?;
    assert_eq!(p1.applied, 0);
    assert_eq!(p1.skipped, 1);
    assert_eq!(p1.cursor_seq, 10);
    assert_eq!(p1.conflicts.len(), 1);
    assert_eq!(p1.conflicts[0].reason, "foreign_key_constraint_conflict");

    let conflicts = client_db.list_sync_conflicts()?;
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].direction, "pull");
    assert_eq!(conflicts[0].retry_count, 0);
    assert_eq!(conflicts[0].table, SyncTable::Jobs);
    assert_eq!(conflicts[0].record_id, job_id);

    // Replaying before parent arrives increments retry_count once per call, not per pass.
    let r1 = client_db.replay_pull_conflicts()?;
    assert_eq!(r1.applied, 0);
    assert_eq!(r1.cursor_seq, 10);
    assert_eq!(client_db.list_sync_conflicts()?[0].retry_count, 1);
    assert_eq!(client_db.get_last_pull_seq()?, 10);

    // Page 2 delivers the missing parent client.
    let mut parent = make_change(
        SyncTable::Clients,
        parent_client_id,
        obj(json!({
            "id": parent_client_id,
            "name": "Late Parent Client",
        })),
        ts,
        None,
    );
    parent.sync_seq = 11;
    let p2 = client_db.apply_sync_pull(&[parent], 11)?;
    assert_eq!(p2.applied, 1);
    assert_eq!(p2.cursor_seq, 11);

    // Replay now applies the child job without changing pull cursor and clears the conflict.
    let r2 = client_db.replay_pull_conflicts()?;
    assert_eq!(r2.applied, 1);
    assert_eq!(r2.cursor_seq, 11);
    assert!(client_db.list_sync_conflicts()?.is_empty());
    assert_eq!(client_db.get_last_pull_seq()?, 11);
    let title: String = client_db.read_conn().query_row(
        "SELECT title FROM jobs WHERE id = ?1",
        params![job_id],
        |r| r.get(0),
    )?;
    assert_eq!(title, "Out-of-order Job");
    Ok(())
}

#[test]
fn retry_sync_conflict_dispatches_pull_and_ignores_retry_cap() -> Result<()> {
    let client_db = Database::open_in_memory()?;
    let parent_client_id = "01950000-0000-7000-8000-000000030101";
    let job_id = "01950000-0000-7000-8000-000000030102";
    let ts = "2025-01-02T10:00:00.000000Z";

    let mut child_job = make_change(
        SyncTable::Jobs,
        job_id,
        obj(json!({
            "id": job_id,
            "client_id": parent_client_id,
            "title": "Manual Retry Job",
        })),
        ts,
        None,
    );
    child_job.sync_seq = 20;
    client_db.apply_sync_pull(&[child_job], 20)?;

    // Exhaust auto-retry cap; replay should skip it.
    client_db.write_conn().execute(
        "UPDATE sync_conflicts SET retry_count = ?1 WHERE table_name = 'jobs' AND record_id = ?2",
        params![MAX_PULL_FK_RETRIES, job_id],
    )?;
    let r = client_db.replay_pull_conflicts()?;
    assert_eq!(r.applied, 0);
    assert_eq!(client_db.list_sync_conflicts()?.len(), 1);

    // Insert parent directly and invoke manual retry_sync_conflict.
    let mut parent = make_change(
        SyncTable::Clients,
        parent_client_id,
        obj(json!({"id": parent_client_id, "name": "Parent Co"})),
        ts,
        None,
    );
    parent.sync_seq = 21;
    client_db.apply_sync_pull(&[parent], 21)?;

    assert!(client_db.retry_sync_conflict(SyncTable::Jobs, job_id)?);
    assert!(client_db.list_sync_conflicts()?.is_empty());
    assert_eq!(client_db.get_last_pull_seq()?, 21);
    Ok(())
}

#[test]
fn not_null_conflict_and_sync_seq_ingress_validation() -> Result<()> {
    let server = Database::open_in_memory()?;
    let client_db = Database::open_in_memory()?;
    let ts = "2025-01-02T10:00:00.000000Z";

    assert!(is_terminal_conflict_reason("not_null_constraint_conflict"));
    assert!(!is_terminal_conflict_reason("lww_future_clock_skew"));

    // Pull rejects next_seq < 0 and sync_seq <= 0.
    assert!(client_db.apply_sync_pull(&[], -1).is_err());
    let mut zero_pull = make_change(
        SyncTable::Tags,
        "01950000-0000-7000-8000-000000030201",
        obj(json!({"id": "01950000-0000-7000-8000-000000030201", "name": "z"})),
        ts,
        None,
    );
    zero_pull.sync_seq = 0;
    assert!(client_db.apply_sync_pull(&[zero_pull], 1).is_err());

    // Push allows sync_seq == 0 and rejects sync_seq < 0.
    let mut neg_push = make_change(
        SyncTable::Tags,
        "01950000-0000-7000-8000-000000030202",
        obj(json!({"id": "01950000-0000-7000-8000-000000030202", "name": "neg"})),
        ts,
        None,
    );
    neg_push.sync_seq = -1;
    assert!(server
        .apply_sync_push(&SyncPushRequest {
            device_id: Some("d".into()),
            changes: vec![neg_push],
        })
        .is_err());

    // Missing NOT NULL column (`name`) classifies as not_null_constraint_conflict and is NOT auto-retried.
    let mut bad_tag = make_change(
        SyncTable::Tags,
        "01950000-0000-7000-8000-000000030203",
        obj(json!({"id": "01950000-0000-7000-8000-000000030203", "name": null})),
        ts,
        None,
    );
    bad_tag.sync_seq = 5;
    let pulled = client_db.apply_sync_pull(&[bad_tag], 5)?;
    assert_eq!(pulled.applied, 0);
    assert_eq!(pulled.conflicts.len(), 1);
    assert_eq!(pulled.conflicts[0].reason, "not_null_constraint_conflict");
    assert_eq!(client_db.list_sync_conflicts()?.len(), 1);
    let replay = client_db.replay_pull_conflicts()?;
    assert_eq!(replay.applied, 0);
    assert_eq!(client_db.list_sync_conflicts()?[0].retry_count, 0);
    Ok(())
}

#[test]
fn canonical_payload_pk_mismatch_and_promote_clears_origin() -> Result<()> {
    // Populated beats sparse/null; 1.0 == 1.
    let populated = obj(json!({"id": "x", "title": "Eng", "salary_min": 1}));
    let sparse = obj(json!({"id": "x", "title": null, "salary_min": 1.0}));
    assert!(
        canonical_payload_key(SyncTable::Jobs, &populated)
            > canonical_payload_key(SyncTable::Jobs, &sparse)
    );
    let int_p = obj(json!({"id": "x", "title": "Eng", "salary_min": 1}));
    let float_p = obj(json!({"id": "x", "title": "Eng", "salary_min": 1.0}));
    assert_eq!(
        canonical_payload_key(SyncTable::Jobs, &int_p),
        canonical_payload_key(SyncTable::Jobs, &float_p)
    );

    // PK mismatch checks.
    assert!(extract_pk_values(
        SyncTable::Tags,
        "id-a",
        &obj(json!({"id": "id-b", "name": "x"}))
    )
    .is_err());
    assert!(extract_pk_values(
        SyncTable::CandidateTags,
        "c1:t1",
        &obj(json!({"candidate_profile_id": "c1", "tag_id": "t2"}))
    )
    .is_err());
    let norm_sf = extract_pk_values(
        SyncTable::SkillAliases,
        "  RustLang  ",
        &obj(json!({"surface_form": "rustlang"})),
    )?;
    assert_eq!(norm_sf, vec!["rustlang".to_string()]);
    assert!(extract_pk_values(
        SyncTable::SkillAliases,
        "rust",
        &obj(json!({"surface_form": "python"}))
    )
    .is_err());

    // promote_unsequenced_changes clears stale sync_row_origins.
    let server = Database::open_in_memory()?;
    let id = "01950000-0000-7000-8000-000000030301";
    let push = server.apply_sync_push(&SyncPushRequest {
        device_id: Some("desktop-1".into()),
        changes: vec![make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "origin-test"})),
            "2025-01-02T10:00:00.000000Z",
            None,
        )],
    })?;
    assert_eq!(push.accepted, 1);
    let origin_before: Option<String> = server
        .read_conn()
        .query_row(
            "SELECT origin_device_id FROM sync_row_origins WHERE table_name = 'tags' AND row_id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    assert_eq!(origin_before.as_deref(), Some("device-a"));

    // Promote any default seed rows first so the fast path and exact count are verified.
    server.promote_unsequenced_changes()?;
    assert_eq!(server.promote_unsequenced_changes()?, 0);

    // Simulate a local server REST edit resetting sync_seq = 0.
    server.write_conn().execute(
        "UPDATE tags SET name = 'origin-edited', sync_seq = 0 WHERE id = ?1",
        params![id],
    )?;
    assert_eq!(server.promote_unsequenced_changes()?, 1);
    let origin_after: Option<String> = server
        .read_conn()
        .query_row(
            "SELECT origin_device_id FROM sync_row_origins WHERE table_name = 'tags' AND row_id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    assert!(origin_after.is_none());
    Ok(())
}

#[test]
fn prepare_write_columns_sanitizes_blob_metadata_symmetrically() -> Result<()> {
    let att_id = "01950000-0000-7000-8000-000000040001";
    let job_id = "01950000-0000-7000-8000-000000040002";
    let pk_vals = vec![att_id.to_string()];

    let incoming = make_change(
        SyncTable::JobAttachments,
        att_id,
        obj(json!({
            "id": att_id,
            "job_id": job_id,
            "file_name": "spec.pdf",
            "file_path": "/remote/server/spec.pdf",
            "file_size": 512,
            "sha256": "sha_new",
            "has_local": 1,
            "has_remote": 1,
            "pending_upload": 1,
            "remote_verified_at": "2025-01-02T10:00:00Z",
            "uploaded_at": "2025-01-02T10:00:00Z",
        })),
        "2025-01-02T10:00:00Z",
        None,
    );

    let find_col = |cols: &[(&'static str, SqlValue)], name: &str| -> Option<SqlValue> {
        cols.iter()
            .find(|(c, _)| *c == name)
            .map(|(_, v)| v.clone())
    };

    // 1. Client pull for new row must NOT copy server file_path, has_local, or pending_upload.
    let pull_new = prepare_write_columns(
        SyncTable::JobAttachments,
        &pk_vals,
        &incoming,
        10,
        true,
        None,
    );
    assert_eq!(
        find_col(&pull_new, "file_path"),
        Some(SqlValue::Text(String::new()))
    );
    assert_eq!(find_col(&pull_new, "has_local"), Some(SqlValue::Integer(0)));
    assert_eq!(
        find_col(&pull_new, "pending_upload"),
        Some(SqlValue::Integer(0))
    );

    // 2. Client pull for SHA-changed row must clear file_path, has_local, and pending_upload.
    let existing_local = make_change(
        SyncTable::JobAttachments,
        att_id,
        obj(json!({
            "id": att_id,
            "job_id": job_id,
            "file_name": "spec.pdf",
            "file_path": "/local/old/spec.pdf",
            "sha256": "sha_old",
            "has_local": 1,
            "pending_upload": 1,
        })),
        "2025-01-01T10:00:00Z",
        None,
    );
    let pull_changed = prepare_write_columns(
        SyncTable::JobAttachments,
        &pk_vals,
        &incoming,
        11,
        true,
        Some(&existing_local),
    );
    assert_eq!(
        find_col(&pull_changed, "file_path"),
        Some(SqlValue::Text(String::new()))
    );
    assert_eq!(
        find_col(&pull_changed, "has_local"),
        Some(SqlValue::Integer(0))
    );
    assert_eq!(
        find_col(&pull_changed, "pending_upload"),
        Some(SqlValue::Integer(0))
    );

    // 3. Server push for new row must NOT persist client-supplied has_local or pending_upload.
    let push_new = prepare_write_columns(
        SyncTable::JobAttachments,
        &pk_vals,
        &incoming,
        12,
        false,
        None,
    );
    assert_eq!(
        find_col(&push_new, "file_path"),
        Some(SqlValue::Text(String::new()))
    );
    assert_eq!(find_col(&push_new, "has_local"), Some(SqlValue::Integer(0)));
    assert_eq!(
        find_col(&push_new, "pending_upload"),
        Some(SqlValue::Integer(0))
    );
    assert_eq!(
        find_col(&push_new, "has_remote"),
        Some(SqlValue::Integer(0))
    );
    assert_eq!(
        find_col(&push_new, "remote_verified_at"),
        Some(SqlValue::Null)
    );

    // 4. Server push for existing row preserves server-side has_local/pending_upload (0/0) instead of trusting client (1/1).
    let existing_server = make_change(
        SyncTable::JobAttachments,
        att_id,
        obj(json!({
            "id": att_id,
            "job_id": job_id,
            "file_name": "spec.pdf",
            "file_path": "/server/spec.pdf",
            "sha256": "sha_new",
            "has_local": 0,
            "has_remote": 1,
            "pending_upload": 0,
            "remote_verified_at": "2025-01-01T11:00:00Z",
        })),
        "2025-01-01T11:00:00Z",
        None,
    );
    let push_existing = prepare_write_columns(
        SyncTable::JobAttachments,
        &pk_vals,
        &incoming,
        13,
        false,
        Some(&existing_server),
    );
    assert_eq!(
        find_col(&push_existing, "has_local"),
        Some(SqlValue::Integer(0))
    );
    assert_eq!(
        find_col(&push_existing, "pending_upload"),
        Some(SqlValue::Integer(0))
    );
    assert_eq!(
        find_col(&push_existing, "file_path"),
        Some(SqlValue::Text("/server/spec.pdf".to_string()))
    );
    assert_eq!(
        find_col(&push_existing, "has_remote"),
        Some(SqlValue::Integer(1))
    );
    Ok(())
}

#[test]
fn replay_pull_conflicts_quarantines_invalid_payloads_without_looping() -> Result<()> {
    let client_db = Database::open_in_memory()?;
    let bad_json_id = "01950000-0000-7000-8000-000000040101";
    let bad_seq_id = "01950000-0000-7000-8000-000000040102";
    let mut zero_seq_change = make_change(
        SyncTable::Jobs,
        bad_seq_id,
        obj(json!({"id": bad_seq_id, "client_id": "missing", "title": "Bad Seq"})),
        "2025-01-02T10:00:00Z",
        None,
    );
    zero_seq_change.sync_seq = 0;
    let zero_seq_json = serde_json::to_string(&zero_seq_change)?;

    client_db.write_conn().execute(
        "INSERT INTO sync_conflicts (
             table_name, record_id, reason, incoming_updated_at, existing_updated_at,
             quarantined_at, direction, change_json, retry_count
         ) VALUES
         ('jobs', ?1, 'foreign_key_constraint_conflict', '2025-01-02T10:00:00Z', '', '2025-01-02T10:00:00Z', 'pull', '{not-json', 0),
         ('jobs', ?2, 'foreign_key_constraint_conflict', '2025-01-02T10:00:00Z', '', '2025-01-02T10:00:00Z', 'pull', ?3, 0)",
        params![bad_json_id, bad_seq_id, zero_seq_json],
    )?;

    let first = client_db.replay_pull_conflicts()?;
    assert_eq!(first.applied, 0);
    assert_eq!(first.skipped, 2);

    let conflicts = client_db.list_sync_conflicts()?;
    assert_eq!(conflicts.len(), 2);
    for c in &conflicts {
        assert_eq!(c.retry_count, MAX_PULL_FK_RETRIES);
    }

    // Second call skips both immediately without re-processing them.
    let second = client_db.replay_pull_conflicts()?;
    assert_eq!(second.applied, 0);
    assert_eq!(second.skipped, 0);
    Ok(())
}

#[test]
fn collect_dirty_changes_page_advances_across_tables_without_duplicates_or_omissions() -> Result<()>
{
    let db = Database::open_in_memory()?;

    // Mark built-in candidate_sources as synced so only rows we insert are dirty.
    db.write_conn()
        .execute("UPDATE candidate_sources SET sync_seq = 1", [])?;

    let mut clients = Vec::new();
    for i in 0..3 {
        let client = db.create_client(&NewClient {
            name: format!("Client {i}"),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        clients.push(client);
    }

    let mut jobs = Vec::new();
    for i in 0..3 {
        let job = db.create_job(&NewJob {
            client_id: clients[i % clients.len()].id.clone(),
            title: format!("Job {i}"),
            department: None,
            location: None,
            employment_type: Some(EmploymentType::FullTime),
            salary_min: None,
            salary_max: None,
            currency: Some("INR".into()),
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: Some(JobStatus::Open),
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;
        jobs.push(job);
    }

    // Add a composite-PK row (candidate_tags) and a natural-PK row (skill_aliases)
    // to verify rowid pagination works across every PK layout.
    let candidate = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Ada".into(),
        last_name: "Lovelace".into(),
        email: Some("ada@example.com".into()),
        ..Default::default()
    })?;
    db.write_conn().execute(
        "INSERT INTO tags (id, name, sync_seq) VALUES ('tag-1', 'rust', 0)",
        [],
    )?;
    db.write_conn().execute(
        "INSERT INTO candidate_tags (candidate_profile_id, tag_id, sync_seq) VALUES (?1, 'tag-1', 0)",
        params![candidate.id],
    )?;
    db.write_conn().execute(
        "INSERT INTO skill_aliases (surface_form, canonical_name, category, sync_seq) VALUES ('rs', 'rust', 'hard_skill', 0)",
        [],
    )?;

    // Also include a synced row that must never be returned.
    db.write_conn().execute(
        "INSERT INTO clients (id, name, sync_seq) VALUES ('synced-client', 'Synced', 42)",
        [],
    )?;

    let expected = db.collect_dirty_changes(None)?;
    let expected_keys: HashSet<(SyncTable, String)> =
        expected.iter().map(|c| (c.table, c.id.clone())).collect();
    assert_eq!(expected.len(), expected_keys.len());
    assert!(expected_keys.len() >= 10);

    // limit == 0 returns empty immediately with no cursor.
    let (empty, empty_cur) = db.collect_dirty_changes_page(None, 0)?;
    assert!(empty.is_empty());
    assert!(empty_cur.is_none());

    // Paginate with multiple small page sizes including 1, 2, 3, and exact total size.
    for page_size in [1usize, 2, 3, expected.len(), expected.len() + 5] {
        let mut cursor = None;
        let mut seen_order = Vec::new();
        let mut seen_set = HashSet::new();
        let mut pages = 0usize;

        loop {
            pages += 1;
            assert!(
                pages <= expected.len() + 2,
                "pagination failed to terminate for page_size={page_size}"
            );
            let (page, next) = db.collect_dirty_changes_page(cursor.as_ref(), page_size)?;
            assert!(page.len() <= page_size);
            for change in page {
                let key = (change.table, change.id.clone());
                assert!(
                    seen_set.insert(key.clone()),
                    "duplicate row {key:?} for page_size={page_size}"
                );
                seen_order.push(key);
            }
            match next {
                Some(next_cur) => {
                    assert_ne!(cursor.as_ref(), Some(&next_cur), "cursor did not advance");
                    cursor = Some(next_cur);
                }
                None => break,
            }
        }

        assert_eq!(
            seen_set, expected_keys,
            "mismatch for page_size={page_size}"
        );
        // Verify topological FK order is preserved across pages.
        for pair in seen_order.windows(2) {
            assert!(
                pair[0].0.topo_rank() <= pair[1].0.topo_rank(),
                "out of topological order: {:?} before {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    Ok(())
}

#[test]
fn lookup_natural_key_conflict_updated_at_covers_job_applications_and_pipeline_stages() -> Result<()>
{
    let db = Database::open_in_memory()?;
    let now = now_sync_timestamp();

    {
        let conn = db.write_conn();
        conn.execute(
            "INSERT INTO clients (id, name, created_at, updated_at, sync_seq) VALUES ('c-lk', 'Acme', ?1, ?1, 1)",
            params![&now],
        )?;
        conn.execute(
            "INSERT INTO jobs (id, client_id, title, created_at, updated_at, sync_seq) VALUES ('j-lk', 'c-lk', 'Engineer', ?1, ?1, 1)",
            params![&now],
        )?;
        conn.execute(
            "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at, sync_seq)
             VALUES ('st-lk', 'j-lk', 'Applied', 0, 'applied', ?1, ?1, 1)",
            params![&now],
        )?;
        conn.execute(
            "INSERT INTO candidate_profiles (id, first_name, last_name, email, created_at, updated_at, sync_seq)
             VALUES ('cand-lk', 'Ada', 'Lovelace', 'ada@example.com', ?1, ?1, 1)",
            params![&now],
        )?;
        conn.execute(
            "INSERT INTO job_applications (id, job_id, candidate_profile_id, current_stage_id, updated_at, sync_seq)
             VALUES ('app-lk', 'j-lk', 'cand-lk', 'st-lk', ?1, 1)",
            params![&now],
        )?;
    }

    let app_change = SyncChange {
        table: SyncTable::JobApplications,
        id: "other-app-id".to_string(),
        payload: serde_json::json!({
            "job_id": "j-lk",
            "candidate_profile_id": "cand-lk",
        })
        .as_object()
        .cloned()
        .unwrap_or_default(),
        updated_at: "2026-06-01T00:00:00.000000Z".to_string(),
        deleted_at: None,
        sync_seq: 0,
        origin_device_id: None,
    };
    let stage_change = SyncChange {
        table: SyncTable::PipelineStages,
        id: "other-stage-id".to_string(),
        payload: serde_json::json!({
            "job_id": "j-lk",
            "position": 0,
        })
        .as_object()
        .cloned()
        .unwrap_or_default(),
        updated_at: "2026-06-01T00:00:00.000000Z".to_string(),
        deleted_at: None,
        sync_seq: 0,
        origin_device_id: None,
    };

    let conn = db.read_conn();
    let app_ts = super::conflicts::lookup_natural_key_conflict_updated_at(&conn, &app_change);
    let stage_ts = super::conflicts::lookup_natural_key_conflict_updated_at(&conn, &stage_change);
    assert_eq!(app_ts, Some(normalize_sync_timestamp(&now)));
    assert_eq!(stage_ts, Some(normalize_sync_timestamp(&now)));
    Ok(())
}

#[test]
fn resolve_sync_conflict_merges_tags_sources_candidates_and_applications() -> Result<()> {
    use crate::models::sync::SyncConflictResolution;

    let db = Database::open_in_memory()?;
    let now = now_sync_timestamp();

    // Seed two colliding tags (different UUIDv7 IDs, same name case-insensitively) via raw SQL.
    let (client_id, job_id, cand_a, cand_b, app_a, app_b, tag_dst, tag_src, src_dst, src_src) = (
        "c-1", "j-1", "cand-dst", "cand-src", "app-dst", "app-src", "tag-dst", "tag-src",
        "src-dst", "src-src",
    );
    {
        let conn = db.write_conn();
        conn.execute(
            "INSERT INTO clients (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'Acme', ?2, ?2, 1)",
            params![client_id, &now],
        )?;
        conn.execute(
            "INSERT INTO jobs (id, client_id, title, created_at, updated_at, sync_seq) VALUES (?1, ?2, 'Rust Dev', ?3, ?3, 1)",
            params![job_id, client_id, &now],
        )?;
        conn.execute(
            "INSERT INTO tags (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'Rust', ?2, ?2, 1)",
            params![tag_dst, &now],
        )?;
        conn.execute(
            "INSERT INTO tags (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'rust-dup', ?2, ?2, -1)",
            params![tag_src, &now],
        )?;
        conn.execute(
            "INSERT INTO candidate_sources (id, key, label, is_default, created_at, updated_at, sync_seq) VALUES (?1, 'meetup', 'Meetup', 0, ?2, ?2, 1)",
            params![src_dst, &now],
        )?;
        conn.execute(
            "INSERT INTO candidate_sources (id, key, label, is_default, created_at, updated_at, sync_seq) VALUES (?1, 'meetup_dup', 'Meetup Dup', 0, ?2, ?2, -1)",
            params![src_src, &now],
        )?;
        conn.execute(
            "INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id, tags, created_at, updated_at, sync_seq)
             VALUES (?1, 'Ada', 'One', 'ada@example.com', 'meetup', ?2, 'Rust', ?3, ?3, 1)",
            params![cand_a, src_dst, &now],
        )?;
        conn.execute(
            "INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id, tags, created_at, updated_at, sync_seq)
             VALUES (?1, 'Ada', 'Two', NULL, 'meetup_dup', ?2, 'rust-dup', ?3, ?3, -1)",
            params![cand_b, src_src, &now],
        )?;
        conn.execute(
            "INSERT INTO candidate_tags (candidate_profile_id, tag_id, updated_at, sync_seq) VALUES (?1, ?2, ?3, 1)",
            params![cand_a, tag_dst, &now],
        )?;
        conn.execute(
            "INSERT INTO candidate_tags (candidate_profile_id, tag_id, updated_at, sync_seq) VALUES (?1, ?2, ?3, 1)",
            params![cand_b, tag_src, &now],
        )?;
        conn.execute(
            "INSERT INTO candidate_notes (id, candidate_profile_id, content, created_at, updated_at, sync_seq) VALUES ('n-src', ?1, 'From duplicate', ?2, ?2, 1)",
            params![cand_b, &now],
        )?;
        conn.execute(
            "INSERT INTO job_applications (id, job_id, candidate_profile_id, updated_at, sync_seq) VALUES (?1, ?2, ?3, ?4, 1)",
            params![app_a, job_id, cand_a, &now],
        )?;
        conn.execute(
            "INSERT INTO job_applications (id, job_id, candidate_profile_id, updated_at, sync_seq) VALUES (?1, ?2, ?3, ?4, -1)",
            params![app_b, job_id, cand_b, &now],
        )?;
        conn.execute(
            "INSERT INTO candidate_notes (id, candidate_profile_id, job_application_id, content, created_at, updated_at, sync_seq)
             VALUES ('n-app', ?1, ?2, 'App note', ?3, ?3, 1)",
            params![cand_b, app_b, &now],
        )?;
        conn.execute(
            "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at) VALUES ('tags', ?1, 'unique_constraint_conflict', ?2)",
            params![tag_src, &now],
        )?;
        conn.execute(
            "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at) VALUES ('candidate_sources', ?1, 'unique_constraint_conflict', ?2)",
            params![src_src, &now],
        )?;
        conn.execute(
            "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at) VALUES ('candidate_profiles', ?1, 'unique_constraint_conflict', ?2)",
            params![cand_b, &now],
        )?;
    }

    // 1. Merge tag_src -> tag_dst
    assert!(db.resolve_sync_conflict(
        SyncTable::Tags,
        tag_src,
        SyncConflictResolution::MergeIntoExisting,
        Some(tag_dst),
    )?);
    // 2. Merge src_src -> src_dst
    assert!(db.resolve_sync_conflict(
        SyncTable::CandidateSources,
        src_src,
        SyncConflictResolution::MergeIntoExisting,
        Some(src_dst),
    )?);
    // 3. Merge cand_b -> cand_a (also merges colliding job_applications app_b -> app_a)
    assert!(db.resolve_sync_conflict(
        SyncTable::CandidateProfiles,
        cand_b,
        SyncConflictResolution::MergeIntoExisting,
        Some(cand_a),
    )?);

    let conn = db.read_conn();
    let src_tag_deleted: Option<String> = conn.query_row(
        "SELECT deleted_at FROM tags WHERE id = ?1",
        params![tag_src],
        |r| r.get(0),
    )?;
    assert!(src_tag_deleted.is_some());

    let src_source_deleted: Option<String> = conn.query_row(
        "SELECT deleted_at FROM candidate_sources WHERE id = ?1",
        params![src_src],
        |r| r.get(0),
    )?;
    assert!(src_source_deleted.is_some());

    let cand_b_deleted: Option<String> = conn.query_row(
        "SELECT deleted_at FROM candidate_profiles WHERE id = ?1",
        params![cand_b],
        |r| r.get(0),
    )?;
    assert!(cand_b_deleted.is_some());

    let app_b_deleted: Option<String> = conn.query_row(
        "SELECT deleted_at FROM job_applications WHERE id = ?1",
        params![app_b],
        |r| r.get(0),
    )?;
    assert!(app_b_deleted.is_some());

    let (note_cand, note_app, note_seq): (String, String, i64) = conn.query_row(
        "SELECT candidate_profile_id, job_application_id, sync_seq FROM candidate_notes WHERE id = 'n-app'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    assert_eq!(note_cand, cand_a);
    assert_eq!(note_app, app_a);
    assert_eq!(note_seq, 0);

    let remaining_conflicts: i64 =
        conn.query_row("SELECT COUNT(*) FROM sync_conflicts", [], |r| r.get(0))?;
    assert_eq!(remaining_conflicts, 0);

    Ok(())
}

#[test]
fn resolve_sync_conflict_keep_both_and_discard_work_for_push_and_pull() -> Result<()> {
    use crate::models::sync::SyncConflictResolution;

    let db = Database::open_in_memory()?;
    let now = now_sync_timestamp();

    {
        let conn = db.write_conn();
        conn.execute(
            "INSERT INTO candidate_profiles (id, first_name, last_name, email, created_at, updated_at, sync_seq)
             VALUES ('cand-dup', 'Grace', 'Hopper', 'grace@example.com', ?1, ?1, -1)",
            params![&now],
        )?;
        conn.execute(
            "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at, direction)
             VALUES ('candidate_profiles', 'cand-dup', 'unique_constraint_conflict', ?1, 'push')",
            params![&now],
        )?;
        conn.execute(
            "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at, direction, change_json)
             VALUES ('tags', 'pull-tag-1', 'unique_constraint_conflict', ?1, 'pull', '{}')",
            params![&now],
        )?;
    }

    // KeepBothClearEmail clears email, resets sync_seq = 0, and removes conflict.
    assert!(db.resolve_sync_conflict(
        SyncTable::CandidateProfiles,
        "cand-dup",
        SyncConflictResolution::KeepBothClearEmail,
        None,
    )?);
    {
        let conn = db.read_conn();
        let (email, seq): (Option<String>, i64) = conn.query_row(
            "SELECT email, sync_seq FROM candidate_profiles WHERE id = 'cand-dup'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(email, None);
        assert_eq!(seq, 0);
    }

    // DiscardLocal on pull conflict removes conflict entry cleanly.
    assert!(db.resolve_sync_conflict(
        SyncTable::Tags,
        "pull-tag-1",
        SyncConflictResolution::DiscardLocal,
        None,
    )?);

    // DiscardLocal on push conflict tombstones the local row and clears conflict.
    {
        let conn = db.write_conn();
        conn.execute(
            "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at, direction)
             VALUES ('candidate_profiles', 'cand-dup', 'unique_constraint_conflict', ?1, 'push')",
            params![&now],
        )?;
    }
    assert!(db.resolve_sync_conflict(
        SyncTable::CandidateProfiles,
        "cand-dup",
        SyncConflictResolution::DiscardLocal,
        None,
    )?);
    let conn = db.read_conn();
    let deleted_at: Option<String> = conn.query_row(
        "SELECT deleted_at FROM candidate_profiles WHERE id = 'cand-dup'",
        [],
        |r| r.get(0),
    )?;
    assert!(deleted_at.is_some());
    let remaining: i64 = conn.query_row("SELECT COUNT(*) FROM sync_conflicts", [], |r| r.get(0))?;
    assert_eq!(remaining, 0);
    Ok(())
}
