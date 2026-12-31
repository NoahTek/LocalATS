use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use localats_core::{db::Database, init_app_runtime};
use localats_mcp::{tools, McpState};
use rmcp::model::{CallToolRequestParams, JsonObject};
use serde_json::{json, Value};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "localats_mcp_tools_{prefix}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn setup_state(prefix: &str) -> (TempDirGuard, McpState) {
    let dir = TempDirGuard::new(prefix);
    let db_path = dir.path.join("tools_test.db");
    let db = Database::open(&db_path).expect("open sqlite db");
    init_app_runtime(&db, false).expect("init_app_runtime");
    (dir, McpState::new(db, false))
}

async fn call_tool(state: &McpState, name: &'static str, args: Value) -> Result<Value, String> {
    let obj: JsonObject = match args {
        Value::Object(map) => map,
        _ => panic!("args must be a JSON object"),
    };
    let req = CallToolRequestParams::new(name).with_arguments(obj);
    let res = tools::call_tool(state, req)
        .await
        .map_err(|e| format!("{:?}: {}", e.code, e.message))?;

    let text = res
        .content
        .first()
        .and_then(|c| c.as_text())
        .map(|t| t.text.clone())
        .unwrap_or_default();

    if res.is_error == Some(true) {
        return Err(format!("Tool '{name}' returned error: {text}"));
    }

    serde_json::from_str(&text).map_err(|e| format!("Failed to parse tool JSON '{text}': {e}"))
}

#[tokio::test]
async fn test_end_to_end_recruiting_workflow() {
    let (_dir, state) = setup_state("e2e_workflow");

    // 1. create_client
    let client = call_tool(
        &state,
        "create_client",
        json!({
            "name": "Acme Robotics",
            "website": "https://acme.example.com"
        }),
    )
    .await
    .expect("create_client");
    let client_id = client["id"].as_str().unwrap().to_string();

    // 2. create_job
    let job = call_tool(
        &state,
        "create_job",
        json!({
            "title": "Senior Rust Engineer",
            "client_id": client_id,
            "location": "Remote",
            "status": "open"
        }),
    )
    .await
    .expect("create_job");
    let job_id = job["job"]["id"].as_str().unwrap().to_string();

    // 3. create_candidate
    let candidate = call_tool(
        &state,
        "create_candidate",
        json!({
            "first_name": "Grace",
            "last_name": "Hopper",
            "email": "grace@example.com",
            "current_title": "Compiler Architect",
            "tags": "systems, compiler"
        }),
    )
    .await
    .expect("create_candidate");
    let candidate_id = candidate["id"].as_str().unwrap().to_string();

    // 4. submit_candidate_to_job
    let application = call_tool(
        &state,
        "submit_candidate_to_job",
        json!({
            "candidate_profile_id": candidate_id,
            "job_id": job_id
        }),
    )
    .await
    .expect("submit_candidate_to_job");
    let application_id = application["id"].as_str().unwrap().to_string();

    // Fetch job board to find a target stage_id
    let board_before = call_tool(&state, "get_job_board", json!({ "job_id": job_id }))
        .await
        .expect("get_job_board");
    let stages = board_before["stages"].as_array().unwrap();
    assert!(stages.len() >= 2, "expected default pipeline stages");
    let target_stage_id = stages[1]["id"].as_str().unwrap().to_string();

    // 5. move_candidate_stage
    let _moved = call_tool(
        &state,
        "move_candidate_stage",
        json!({
            "application_id": application_id,
            "target_stage_id": target_stage_id
        }),
    )
    .await
    .expect("move_candidate_stage");

    // 6. update_application_rating
    let rated = call_tool(
        &state,
        "update_application_rating",
        json!({
            "application_id": application_id,
            "rating": 5
        }),
    )
    .await
    .expect("update_application_rating");
    assert_eq!(rated["rating"].as_i64(), Some(5));

    // 7. add_candidate_note
    let _note = call_tool(
        &state,
        "add_candidate_note",
        json!({
            "candidate_id": candidate_id,
            "content": "Strong systems background.",
            "pinned": true
        }),
    )
    .await
    .expect("add_candidate_note");

    // 8. create_calendar_event
    let _event = call_tool(
        &state,
        "create_calendar_event",
        json!({
            "title": "Technical Screen - Grace Hopper",
            "event_type": "interview",
            "starts_at": "2026-12-21T15:00:00Z",
            "ends_at": "2026-12-21T16:00:00Z",
            "candidate_profile_id": candidate_id,
            "job_id": job_id
        }),
    )
    .await
    .expect("create_calendar_event");

    // 9. search_candidates / get_job_board / get_overview
    let search = call_tool(&state, "search_candidates", json!({ "query": "Hopper" }))
        .await
        .expect("search_candidates");
    let items = search["candidates"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|c| c["id"].as_str() == Some(candidate_id.as_str())),
        "expected Grace Hopper in search results: {search}"
    );

    let board_after = call_tool(&state, "get_job_board", json!({ "job_id": job_id }))
        .await
        .expect("get_job_board after");
    let stage_cards = board_after["cards"]
        .as_array()
        .unwrap_or_else(|| panic!("missing cards in board_after: {board_after}"));
    assert!(
        stage_cards.iter().any(|c| {
            c["candidate_profile_id"].as_str() == Some(candidate_id.as_str())
                && c["stage_id"].as_str() == Some(target_stage_id.as_str())
        }),
        "expected candidate card in target stage: {board_after}"
    );

    let overview = call_tool(&state, "get_overview", json!({}))
        .await
        .expect("get_overview");
    let overview_jobs = overview["jobs"].as_array().unwrap();
    assert!(
        overview_jobs
            .iter()
            .any(|j| j["id"].as_str() == Some(job_id.as_str())),
        "expected job in overview: {overview}"
    );
}

#[tokio::test]
async fn test_partial_updates_preserve_omitted_and_clear_null_fields() {
    let (_dir, state) = setup_state("partial_updates");

    // Client partial update
    let client = call_tool(
        &state,
        "create_client",
        json!({
            "name": "Beta Corp",
            "contact_email": "ops@beta.example.com",
            "website": "https://beta.example.com"
        }),
    )
    .await
    .expect("create_client");
    let client_id = client["id"].as_str().unwrap().to_string();

    let updated_client = call_tool(
        &state,
        "update_client",
        json!({
            "client_id": client_id,
            "contact_email": null
        }),
    )
    .await
    .expect("update_client");
    assert_eq!(updated_client["name"], "Beta Corp");
    assert_eq!(updated_client["website"], "https://beta.example.com");
    assert!(updated_client["contact_email"].is_null());

    // Job partial update
    let job = call_tool(
        &state,
        "create_job",
        json!({
            "title": "Staff Engineer",
            "client_id": client_id,
            "location": "NYC",
            "description": "Build distributed systems"
        }),
    )
    .await
    .expect("create_job");
    let job_id = job["job"]["id"].as_str().unwrap().to_string();

    let updated_job = call_tool(
        &state,
        "update_job",
        json!({
            "job_id": job_id,
            "location": null
        }),
    )
    .await
    .expect("update_job");
    assert_eq!(updated_job["title"], "Staff Engineer");
    assert_eq!(updated_job["description"], "Build distributed systems");
    assert!(updated_job["location"].is_null());

    // Candidate partial update
    let cand = call_tool(
        &state,
        "create_candidate",
        json!({
            "first_name": "Alan",
            "last_name": "Turing",
            "email": "alan@example.com",
            "phone": "+1-555-0100",
            "location": "London"
        }),
    )
    .await
    .expect("create_candidate");
    let cand_id = cand["id"].as_str().unwrap().to_string();

    let updated_cand = call_tool(
        &state,
        "update_candidate",
        json!({
            "candidate_id": cand_id,
            "phone": null
        }),
    )
    .await
    .expect("update_candidate");
    assert_eq!(updated_cand["first_name"], "Alan");
    assert_eq!(updated_cand["location"], "London");
    assert!(updated_cand["phone"].is_null());
}

#[tokio::test]
async fn test_destructive_confirmation_guard() {
    let (_dir, state) = setup_state("delete_guard");

    let client = call_tool(&state, "create_client", json!({ "name": "Temp Client" }))
        .await
        .expect("create_client");
    let client_id = client["id"].as_str().unwrap().to_string();

    let job = call_tool(
        &state,
        "create_job",
        json!({ "title": "Temp Job", "client_id": client_id }),
    )
    .await
    .expect("create_job");
    let job_id = job["job"]["id"].as_str().unwrap().to_string();

    let cand = call_tool(
        &state,
        "create_candidate",
        json!({ "first_name": "Temp", "last_name": "Candidate" }),
    )
    .await
    .expect("create_candidate");
    let cand_id = cand["id"].as_str().unwrap().to_string();

    // Without confirm: true -> must be rejected
    assert!(call_tool(
        &state,
        "delete_candidate",
        json!({ "candidate_id": cand_id })
    )
    .await
    .is_err());
    assert!(call_tool(&state, "delete_job", json!({ "job_id": job_id }))
        .await
        .is_err());
    assert!(
        call_tool(&state, "delete_client", json!({ "client_id": client_id }))
            .await
            .is_err()
    );

    // With confirm: true -> must succeed
    call_tool(
        &state,
        "delete_candidate",
        json!({ "candidate_id": cand_id, "confirm": true }),
    )
    .await
    .expect("delete_candidate with confirm");

    call_tool(
        &state,
        "delete_job",
        json!({ "job_id": job_id, "confirm": true }),
    )
    .await
    .expect("delete_job with confirm");

    call_tool(
        &state,
        "delete_client",
        json!({ "client_id": client_id, "confirm": true }),
    )
    .await
    .expect("delete_client with confirm");
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Write a minimal valid uncompressed (STORE) ZIP containing `word/document.xml`.
fn write_minimal_docx(path: &std::path::Path, text: &str) {
    let name = b"word/document.xml";
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body>
</w:document>"#
    );
    let data = xml.as_bytes();
    let crc = crc32(data);
    let len = data.len() as u32;
    let name_len = name.len() as u16;

    let mut out = Vec::new();
    // Local file header
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.extend_from_slice(&0u16.to_le_bytes()); // method STORE
    out.extend_from_slice(&0u16.to_le_bytes()); // mod time
    out.extend_from_slice(&0u16.to_le_bytes()); // mod date
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra len
    out.extend_from_slice(name);
    out.extend_from_slice(data);

    let cd_offset = out.len() as u32;
    // Central directory header
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes()); // version made by
    out.extend_from_slice(&20u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.extend_from_slice(&0u16.to_le_bytes()); // method STORE
    out.extend_from_slice(&0u16.to_le_bytes()); // mod time
    out.extend_from_slice(&0u16.to_le_bytes()); // mod date
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra len
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out.extend_from_slice(&0u16.to_le_bytes()); // disk start
    out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    out.extend_from_slice(&0u32.to_le_bytes()); // local header offset
    out.extend_from_slice(name);

    let cd_size = (out.len() as u32) - cd_offset;
    // End of central directory record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
    out.extend_from_slice(&1u16.to_le_bytes()); // entries on disk
    out.extend_from_slice(&1u16.to_le_bytes()); // total entries
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    std::fs::write(path, out).expect("write minimal docx");
}

#[tokio::test]
async fn test_preview_and_commit_ingest_resumes_direct_file() {
    let (dir, state) = setup_state("preview_commit_docx");
    let docx_path = dir.path.join("jane_doe_resume.docx");
    write_minimal_docx(
        &docx_path,
        "Jane Doe | jane.doe@example.com | Senior Rust Developer",
    );

    let preview = call_tool(
        &state,
        "preview_ingest_resumes",
        json!({
            "paths": [docx_path.to_str().unwrap()],
            "include_resume_text": true
        }),
    )
    .await
    .expect("preview_ingest_resumes");

    let items = preview["items"].as_array().expect("preview items array");
    assert_eq!(items.len(), 1, "expected 1 preview item: {preview}");
    let item = &items[0];
    let staged_path = item["staged_path"].as_str().expect("staged_path");
    assert!(!staged_path.is_empty());

    let commit = call_tool(
        &state,
        "commit_ingest_resumes",
        json!({
            "items": [{
                "staged_path": staged_path,
                "file_name": item["file_name"].as_str().unwrap_or("jane_doe_resume.docx"),
                "first_name": "Jane",
                "last_name": "Doe",
                "email": "jane.doe@example.com",
                "update_if_duplicate": false
            }]
        }),
    )
    .await
    .expect("commit_ingest_resumes");

    assert_eq!(
        commit["created"].as_u64(),
        Some(1),
        "commit response: {commit}"
    );
    assert_eq!(commit["errors"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn test_note_partial_updates_preserve_omitted_fields() {
    let (_dir, state) = setup_state("note_partial_updates");

    let client = call_tool(&state, "create_client", json!({ "name": "Note Corp" }))
        .await
        .expect("create_client");
    let client_id = client["id"].as_str().unwrap().to_string();

    let job = call_tool(
        &state,
        "create_job",
        json!({ "title": "QA Lead", "client_id": client_id }),
    )
    .await
    .expect("create_job");
    let job_id = job["job"]["id"].as_str().unwrap().to_string();

    let cand = call_tool(
        &state,
        "create_candidate",
        json!({ "first_name": "Ada", "last_name": "Notes" }),
    )
    .await
    .expect("create_candidate");
    let cand_id = cand["id"].as_str().unwrap().to_string();

    let app = call_tool(
        &state,
        "submit_candidate_to_job",
        json!({ "candidate_profile_id": cand_id, "job_id": job_id }),
    )
    .await
    .expect("submit_candidate_to_job");
    let app_id = app["id"].as_str().unwrap().to_string();

    let event = call_tool(
        &state,
        "create_calendar_event",
        json!({
            "title": "Sync",
            "event_type": "interview",
            "starts_at": "2026-12-22T10:00:00Z",
            "ends_at": "2026-12-22T11:00:00Z"
        }),
    )
    .await
    .expect("create_calendar_event");
    let event_id = event["id"].as_str().unwrap().to_string();

    // Candidate note: preserve pinned and job_application_id when omitted
    let c_note = call_tool(
        &state,
        "add_candidate_note",
        json!({
            "candidate_id": cand_id,
            "content": "initial candidate note",
            "pinned": true,
            "job_application_id": app_id
        }),
    )
    .await
    .expect("add_candidate_note");
    let c_note_id = c_note["id"].as_str().unwrap().to_string();

    let c_note_updated = call_tool(
        &state,
        "update_candidate_note",
        json!({
            "note_id": c_note_id,
            "content": "updated candidate note"
        }),
    )
    .await
    .expect("update_candidate_note");
    assert_eq!(c_note_updated["content"], "updated candidate note");
    assert_eq!(c_note_updated["pinned"], true);
    assert_eq!(
        c_note_updated["job_application_id"].as_str(),
        Some(app_id.as_str())
    );

    // Client note: preserve pinned
    let cl_note = call_tool(
        &state,
        "add_client_note",
        json!({ "client_id": client_id, "content": "initial client note", "pinned": true }),
    )
    .await
    .expect("add_client_note");
    let cl_note_id = cl_note["id"].as_str().unwrap().to_string();
    let cl_note_updated = call_tool(
        &state,
        "update_client_note",
        json!({ "note_id": cl_note_id, "content": "updated client note" }),
    )
    .await
    .expect("update_client_note");
    assert_eq!(cl_note_updated["content"], "updated client note");
    assert_eq!(cl_note_updated["pinned"], true);

    // Job note: preserve pinned
    let j_note = call_tool(
        &state,
        "add_job_note",
        json!({ "job_id": job_id, "content": "initial job note", "pinned": true }),
    )
    .await
    .expect("add_job_note");
    let j_note_id = j_note["id"].as_str().unwrap().to_string();
    let j_note_updated = call_tool(
        &state,
        "update_job_note",
        json!({ "note_id": j_note_id, "content": "updated job note" }),
    )
    .await
    .expect("update_job_note");
    assert_eq!(j_note_updated["content"], "updated job note");
    assert_eq!(j_note_updated["pinned"], true);

    // Event note: preserve pinned
    let e_note = call_tool(
        &state,
        "add_event_note",
        json!({ "event_id": event_id, "content": "initial event note", "pinned": true }),
    )
    .await
    .expect("add_event_note");
    let e_note_id = e_note["id"].as_str().unwrap().to_string();
    let e_note_updated = call_tool(
        &state,
        "update_event_note",
        json!({ "note_id": e_note_id, "content": "updated event note" }),
    )
    .await
    .expect("update_event_note");
    assert_eq!(e_note_updated["content"], "updated event note");
    assert_eq!(e_note_updated["pinned"], true);
}

#[tokio::test]
async fn test_unknown_tool_returns_invalid_params() {
    let (_dir, state) = setup_state("unknown_tool");
    let req = CallToolRequestParams::new("nonexistent_tool").with_arguments(JsonObject::new());
    let err = tools::call_tool(&state, req)
        .await
        .expect_err("unknown tool should return error");
    assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
    assert_eq!(err.code.0, -32602);
}

#[tokio::test]
async fn test_taxonomy_tools_tags_sources_and_skill_aliases() {
    let (_dir, state) = setup_state("taxonomy_tools");

    // Tags: create_tag / list_tags
    let created_tag = call_tool(
        &state,
        "create_tag",
        json!({ "name": "distributed-systems" }),
    )
    .await
    .expect("create_tag");
    let tag_id = created_tag["id"].as_str().unwrap().to_string();
    assert_eq!(created_tag["name"], "distributed-systems");

    let tags_resp = call_tool(&state, "list_tags", json!({}))
        .await
        .expect("list_tags");
    let tags = tags_resp["tags"].as_array().unwrap();
    assert!(tags
        .iter()
        .any(|t| t["id"].as_str() == Some(tag_id.as_str())));

    // Sources: create_source / list_sources
    let created_source = call_tool(&state, "create_source", json!({ "label": "RustConf" }))
        .await
        .expect("create_source");
    let source_id = created_source["id"].as_str().unwrap().to_string();
    assert_eq!(created_source["label"], "RustConf");

    let sources_resp = call_tool(&state, "list_sources", json!({}))
        .await
        .expect("list_sources");
    let sources = sources_resp["sources"].as_array().unwrap();
    assert!(sources
        .iter()
        .any(|s| s["id"].as_str() == Some(source_id.as_str())));

    // Skill aliases: upsert_skill_alias / list_skill_aliases
    let alias = call_tool(
        &state,
        "upsert_skill_alias",
        json!({
            "surface_form": "rs-lang",
            "canonical_name": "Rust",
            "category": "hard_skill"
        }),
    )
    .await
    .expect("upsert_skill_alias");
    assert_eq!(alias["surface_form"], "rs-lang");
    assert_eq!(alias["canonical_name"], "Rust");

    let aliases_resp = call_tool(&state, "list_skill_aliases", json!({}))
        .await
        .expect("list_skill_aliases");
    let aliases = aliases_resp["aliases"].as_array().unwrap();
    assert!(aliases
        .iter()
        .any(|a| a["surface_form"] == "rs-lang" && a["canonical_name"] == "Rust"));
}

#[tokio::test]
async fn test_resume_text_and_application_updates() {
    let (dir, state) = setup_state("resume_text_and_app_updates");

    // Ingest a resume via preview + commit so we have a real stored resume
    let docx_path = dir.path.join("linus_resume.docx");
    write_minimal_docx(
        &docx_path,
        "Linus Example | linus@example.com | Kernel and Systems Engineer",
    );

    let preview = call_tool(
        &state,
        "preview_ingest_resumes",
        json!({
            "paths": [docx_path.to_str().unwrap()],
            "include_resume_text": true
        }),
    )
    .await
    .expect("preview_ingest_resumes");
    let item = &preview["items"][0];

    let commit = call_tool(
        &state,
        "commit_ingest_resumes",
        json!({
            "items": [{
                "staged_path": item["staged_path"].as_str().unwrap(),
                "file_name": item["file_name"].as_str().unwrap(),
                "first_name": "Linus",
                "last_name": "Example",
                "email": "linus@example.com",
                "update_if_duplicate": false
            }]
        }),
    )
    .await
    .expect("commit_ingest_resumes");
    let candidate_id = commit["ingested"][0]["profile"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let resume_id = commit["ingested"][0]["resume"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // get_resume_text by candidate_id
    let text_before = call_tool(
        &state,
        "get_resume_text",
        json!({ "candidate_id": candidate_id }),
    )
    .await
    .expect("get_resume_text");
    assert_eq!(text_before["resume_id"].as_str(), Some(resume_id.as_str()));
    assert!(text_before["text"]
        .as_str()
        .unwrap()
        .contains("Kernel and Systems Engineer"));

    // update_candidate_resume_text + verify via get_resume_text
    let updated_raw = "Updated Resume Text: Staff Rust & Distributed Systems Architect";
    let updated_details = call_tool(
        &state,
        "update_candidate_resume_text",
        json!({
            "candidate_id": candidate_id,
            "resume_id": resume_id,
            "raw_text": updated_raw,
            "include_resume_text": true
        }),
    )
    .await
    .expect("update_candidate_resume_text");
    assert_eq!(updated_details["resumes"][0]["raw_text"], updated_raw);

    let text_after = call_tool(&state, "get_resume_text", json!({ "resume_id": resume_id }))
        .await
        .expect("get_resume_text after update");
    assert_eq!(text_after["text"], updated_raw);
    assert_eq!(text_after["has_more"], false);

    // Application rating & status updates
    let client = call_tool(&state, "create_client", json!({ "name": "Kernel Corp" }))
        .await
        .expect("create_client");
    let job = call_tool(
        &state,
        "create_job",
        json!({
            "client_id": client["id"].as_str().unwrap(),
            "title": "Principal Systems Engineer",
            "status": "open"
        }),
    )
    .await
    .expect("create_job");
    let app = call_tool(
        &state,
        "submit_candidate_to_job",
        json!({
            "job_id": job["job"]["id"].as_str().unwrap(),
            "candidate_profile_id": candidate_id
        }),
    )
    .await
    .expect("submit_candidate_to_job");
    let application_id = app["id"].as_str().unwrap().to_string();

    let rated = call_tool(
        &state,
        "update_application_rating",
        json!({ "application_id": application_id, "rating": 4 }),
    )
    .await
    .expect("update_application_rating set");
    assert_eq!(rated["rating"].as_i64(), Some(4));

    let cleared = call_tool(
        &state,
        "update_application_rating",
        json!({ "application_id": application_id, "rating": null }),
    )
    .await
    .expect("update_application_rating clear");
    assert!(cleared["rating"].is_null());

    let status_resp = call_tool(
        &state,
        "update_application_status",
        json!({ "application_id": application_id, "status": "hired" }),
    )
    .await
    .expect("update_application_status");
    assert_eq!(status_resp["status"], "hired");
}

#[tokio::test]
async fn search_candidates_filters_by_tag() {
    let (_dir, state) = setup_state("search_tag");
    let rust_cand = call_tool(
        &state,
        "create_candidate",
        json!({
            "first_name": "Ada",
            "last_name": "Rustacean",
            "tags": "rust, systems"
        }),
    )
    .await
    .expect("create rust candidate");
    let py_cand = call_tool(
        &state,
        "create_candidate",
        json!({
            "first_name": "Guido",
            "last_name": "Pythonista",
            "tags": "python, data"
        }),
    )
    .await
    .expect("create python candidate");

    let filtered = call_tool(&state, "search_candidates", json!({ "tag": "  rust  " }))
        .await
        .expect("search_candidates with tag");
    let items = filtered["candidates"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], rust_cand["id"]);

    let empty_tag = call_tool(&state, "search_candidates", json!({ "tag": "   " }))
        .await
        .expect("search_candidates with blank tag");
    let all_ids: Vec<&str> = empty_tag["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert!(all_ids.contains(&rust_cand["id"].as_str().unwrap()));
    assert!(all_ids.contains(&py_cand["id"].as_str().unwrap()));

    let oversized = "t".repeat(10_000);
    let err = call_tool(&state, "search_candidates", json!({ "tag": oversized }))
        .await
        .expect_err("oversized tag should fail validation");
    assert!(
        err.to_string().contains("tag"),
        "unexpected validation error: {err}"
    );
}
