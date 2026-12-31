use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use localats_core::{db::Database, init_app_runtime};
use localats_mcp::{LocalAtsMcpServer, McpState};
use rmcp::{ServerHandler, ServiceExt};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "localats_mcp_test_{prefix}_{}_{}",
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

fn setup_state(prefix: &str, read_only: bool, seed: bool) -> (TempDirGuard, McpState) {
    let dir = TempDirGuard::new(prefix);
    let db_path = dir.path.join("test_ats.db");
    let db = Database::open(&db_path).expect("open sqlite db");
    init_app_runtime(&db, seed).expect("init_app_runtime");
    (dir, McpState::new(db, read_only))
}

struct McpTestClient {
    reader: BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    writer: tokio::io::WriteHalf<tokio::io::DuplexStream>,
    server_task: tokio::task::JoinHandle<()>,
    next_id: i64,
}

impl McpTestClient {
    async fn start(state: McpState) -> Self {
        let (client_io, server_io) = tokio::io::duplex(256 * 1024);
        let server = LocalAtsMcpServer::new(state);
        let server_task = tokio::spawn(async move {
            let running = server.serve(server_io).await.expect("serve duplex");
            let _ = running.waiting().await;
        });

        let (read_half, write_half) = tokio::io::split(client_io);
        let mut client = Self {
            reader: BufReader::new(read_half),
            writer: write_half,
            server_task,
            next_id: 1,
        };

        let init_resp = client
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": { "name": "test-client", "version": "0.1.0" }
                }),
            )
            .await;
        assert!(
            init_resp.get("result").is_some(),
            "initialize should succeed: {init_resp}"
        );
        client.notify("notifications/initialized", json!({})).await;
        client
    }

    async fn send_json(&mut self, msg: &Value) {
        let mut line = serde_json::to_string(msg).expect("serialize json");
        line.push('\n');
        self.writer
            .write_all(line.as_bytes())
            .await
            .expect("write json line");
        self.writer.flush().await.expect("flush");
    }

    async fn notify(&mut self, method: &str, params: Value) {
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        }))
        .await;
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send_json(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }))
        .await;

        let mut line = String::new();
        loop {
            line.clear();
            let n = self
                .reader
                .read_line(&mut line)
                .await
                .expect("read response line");
            assert!(n > 0, "unexpected EOF waiting for response id {id}");
            let val: Value = serde_json::from_str(&line).expect("valid JSON-RPC response");
            if val.get("id").and_then(|v| v.as_i64()) == Some(id) {
                return val;
            }
        }
    }

    async fn close(self) {
        drop(self.writer);
        drop(self.reader);
        let _ = self.server_task.await;
    }
}

#[tokio::test]
async fn test_server_info_tools_resources_and_prompts() {
    let (_dir, state) = setup_state("protocol_full", false, true);
    let server = LocalAtsMcpServer::new(state.clone());

    let info = server.get_info();
    assert_eq!(info.server_info.name, "localats-mcp");
    assert!(info.capabilities.tools.is_some());
    assert!(info.capabilities.resources.is_some());
    assert!(info.capabilities.prompts.is_some());

    let mut client = McpTestClient::start(state).await;

    // 1. tools/list
    let tools_resp = client.request("tools/list", json!({})).await;
    let tools = tools_resp["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert!(
        tools.len() >= 25,
        "expected full tool catalog, got {}",
        tools.len()
    );
    assert!(tools.iter().any(|t| t["name"] == "get_overview"));
    assert!(tools.iter().any(|t| t["name"] == "create_candidate"));

    // 2. resources/list
    let res_list = client.request("resources/list", json!({})).await;
    let resources = res_list["result"]["resources"]
        .as_array()
        .expect("resources array");
    assert_eq!(resources.len(), 7);
    for expected_uri in [
        "localats://overview",
        "localats://jobs",
        "localats://clients",
        "localats://calendar/events",
        "localats://taxonomy/skills",
        "localats://sources",
        "localats://tags",
    ] {
        assert!(
            resources.iter().any(|r| r["uri"] == expected_uri),
            "missing static resource {expected_uri}"
        );
    }

    // 3. resources/templates/list
    let tmpl_list = client.request("resources/templates/list", json!({})).await;
    let templates = tmpl_list["result"]["resourceTemplates"]
        .as_array()
        .expect("resourceTemplates array");
    assert_eq!(templates.len(), 6);

    // 4. resources/read (static)
    for uri in [
        "localats://overview",
        "localats://jobs",
        "localats://clients",
    ] {
        let read_res = client
            .request("resources/read", json!({ "uri": uri }))
            .await;
        let contents = read_res["result"]["contents"]
            .as_array()
            .unwrap_or_else(|| panic!("expected contents for {uri}: {read_res}"));
        assert_eq!(
            contents[0]["mimeType"].as_str(),
            Some("application/json"),
            "expected application/json mimeType for {uri}: {read_res}"
        );
    }

    // 4b. text_resource returns text/plain mimeType (dynamically locate a seeded candidate with a resume)
    let search_resp = client
        .request(
            "tools/call",
            json!({
                "name": "search_candidates",
                "arguments": { "limit": 25 }
            }),
        )
        .await;
    let search_json: Value = serde_json::from_str(
        search_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("search_candidates text"),
    )
    .expect("search_candidates json");
    let candidates = search_json["candidates"]
        .as_array()
        .expect("candidates array");
    let mut resume_candidate_id = None;
    for cand in candidates {
        let cid = cand["id"].as_str().unwrap().to_string();
        let details_resp = client
            .request(
                "tools/call",
                json!({
                    "name": "get_candidate_details",
                    "arguments": { "candidate_id": cid }
                }),
            )
            .await;
        let details_json: Value = serde_json::from_str(
            details_resp["result"]["content"][0]["text"]
                .as_str()
                .expect("get_candidate_details text"),
        )
        .expect("get_candidate_details json");
        if details_json["resumes"]
            .as_array()
            .is_some_and(|r| !r.is_empty())
        {
            resume_candidate_id = Some(cid);
            break;
        }
    }
    let resume_candidate_id =
        resume_candidate_id.expect("expected at least one seeded candidate with a resume");
    let resume_text_res = client
        .request(
            "resources/read",
            json!({ "uri": format!("localats://candidates/{resume_candidate_id}/resume") }),
        )
        .await;
    let resume_contents = resume_text_res["result"]["contents"]
        .as_array()
        .unwrap_or_else(|| panic!("expected contents for resume text: {resume_text_res}"));
    assert_eq!(
        resume_contents[0]["mimeType"].as_str(),
        Some("text/plain"),
        "expected text/plain mimeType for resume text: {resume_text_res}"
    );

    // Create a job & candidate so we can test templated resources and prompts
    let create_client = client
        .request(
            "tools/call",
            json!({
                "name": "create_client",
                "arguments": { "name": "Protocol Test Corp" }
            }),
        )
        .await;
    let client_json: Value = serde_json::from_str(
        create_client["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let client_id = client_json["id"].as_str().unwrap().to_string();

    let create_job = client
        .request(
            "tools/call",
            json!({
                "name": "create_job",
                "arguments": {
                    "title": "Rust Systems Engineer",
                    "client_id": client_id,
                    "status": "open"
                }
            }),
        )
        .await;
    let job_json: Value =
        serde_json::from_str(create_job["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let job_id = job_json["job"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("missing job id in create_job response: {job_json}"))
        .to_string();

    let create_cand = client
        .request(
            "tools/call",
            json!({
                "name": "create_candidate",
                "arguments": {
                    "first_name": "Ada",
                    "last_name": "Lovelace",
                    "email": "ada@example.com"
                }
            }),
        )
        .await;
    let cand_text = create_cand["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("create_candidate failed: {create_cand}"));
    let cand_json: Value = serde_json::from_str(cand_text).unwrap();
    let candidate_id = cand_json["id"].as_str().unwrap().to_string();

    // 5. resources/read (templated)
    for uri in [
        format!("localats://jobs/{job_id}"),
        format!("localats://jobs/{job_id}/board"),
        format!("localats://clients/{client_id}"),
        format!("localats://candidates/{candidate_id}"),
    ] {
        let read_res = client
            .request("resources/read", json!({ "uri": uri }))
            .await;
        assert!(
            read_res["result"]["contents"].as_array().is_some(),
            "expected contents for templated {uri}: {read_res}"
        );
    }

    // 6. resources/read (404 / invalid URI)
    let bad_scheme = client
        .request("resources/read", json!({ "uri": "http://example.com" }))
        .await;
    assert!(bad_scheme.get("error").is_some());

    let missing_job = client
        .request("resources/read", json!({ "uri": "localats://jobs/999999" }))
        .await;
    assert!(missing_job.get("error").is_some());

    // parse_resource_id rejects 0 and negative IDs
    for bad_uri in ["localats://jobs/0", "localats://jobs/-1"] {
        let bad_id = client
            .request("resources/read", json!({ "uri": bad_uri }))
            .await;
        assert!(
            bad_id.get("error").is_some(),
            "expected error for invalid resource ID {bad_uri}: {bad_id}"
        );
    }

    // 7. prompts/list
    let prompts_resp = client.request("prompts/list", json!({})).await;
    let prompts = prompts_resp["result"]["prompts"]
        .as_array()
        .expect("prompts array");
    assert_eq!(prompts.len(), 4);

    // 8. prompts/get (all 4 prompts)
    let prompt_calls = [
        (
            "screen_candidates_for_job",
            json!({ "job_id": job_id.to_string() }),
        ),
        (
            "interview_prep_brief",
            json!({ "candidate_id": candidate_id.to_string(), "job_id": job_id.to_string() }),
        ),
        ("pipeline_status_digest", json!({ "days_lookahead": "7" })),
        (
            "client_shortlist_summary",
            json!({ "job_id": job_id.to_string() }),
        ),
    ];

    for (name, args) in prompt_calls {
        let resp = client
            .request("prompts/get", json!({ "name": name, "arguments": args }))
            .await;
        let messages = resp["result"]["messages"]
            .as_array()
            .unwrap_or_else(|| panic!("expected messages for prompt {name}: {resp}"));
        assert!(
            !messages.is_empty(),
            "prompt {name} returned empty messages"
        );
    }

    client.close().await;
}

#[tokio::test]
async fn test_read_only_mode_filters_tools_and_blocks_writes() {
    let (_dir, state) = setup_state("read_only", true, false);
    let server = LocalAtsMcpServer::new(state.clone());
    assert!(server
        .get_info()
        .instructions
        .unwrap_or_default()
        .contains("READ-ONLY"));

    let mut client = McpTestClient::start(state).await;

    let tools_resp = client.request("tools/list", json!({})).await;
    let tools = tools_resp["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert!(!tools.is_empty());
    for tool in tools {
        let read_only_hint = tool["annotations"]["readOnlyHint"].as_bool();
        assert_eq!(
            read_only_hint,
            Some(true),
            "non-read-only tool exposed in read-only mode: {}",
            tool["name"]
        );
    }

    let write_resp = client
        .request(
            "tools/call",
            json!({
                "name": "create_candidate",
                "arguments": { "first_name": "Blocked", "last_name": "User" }
            }),
        )
        .await;
    let is_tool_error = write_resp["result"]["isError"].as_bool() == Some(true);
    let is_rpc_error = write_resp.get("error").is_some();
    assert!(
        is_tool_error || is_rpc_error,
        "expected error when calling write tool in read-only mode: {write_resp}"
    );

    client.close().await;
}

#[test]
fn test_stdio_framing_hygiene() {
    let dir = TempDirGuard::new("stdio_hygiene");
    let bin_path = env!("CARGO_BIN_EXE_localats-mcp");

    let mut child = Command::new(bin_path)
        .arg("--data-dir")
        .arg(&dir.path)
        .arg("--no-seed")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn localats-mcp binary");

    {
        let mut stdin = child.stdin.take().expect("open stdin");
        let requests = [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": { "name": "stdio-hygiene-test", "version": "0.1.0" }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized",
                "params": {}
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": {}
            }),
        ];
        for req in requests {
            let line = serde_json::to_string(&req).unwrap();
            writeln!(stdin, "{line}").expect("write to stdin");
        }
        stdin.flush().expect("flush stdin");
        // Drop stdin to signal EOF so the stdio server exits cleanly.
    }

    let output = child.wait_with_output().expect("wait for localats-mcp");
    assert!(
        output.status.success(),
        "localats-mcp exited with {:?}, stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout_str = String::from_utf8(output.stdout).expect("stdout must be valid UTF-8");
    let lines: Vec<&str> = stdout_str
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert!(
        lines.len() >= 2,
        "expected at least 2 JSON-RPC responses on stdout, got: {stdout_str}"
    );

    let mut saw_init = false;
    let mut saw_tools = false;
    for line in lines {
        let parsed: Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("non-JSON-RPC line on stdout: {line:?} ({e})"));
        assert_eq!(parsed["jsonrpc"], "2.0");
        match parsed.get("id").and_then(|v| v.as_i64()) {
            Some(1) => {
                assert!(parsed.get("result").is_some(), "init failed: {parsed}");
                saw_init = true;
            }
            Some(2) => {
                assert!(
                    parsed["result"]["tools"].as_array().is_some(),
                    "tools/list failed: {parsed}"
                );
                saw_tools = true;
            }
            _ => {}
        }
    }

    assert!(saw_init, "missing initialize response on stdout");
    assert!(saw_tools, "missing tools/list response on stdout");
}

#[tokio::test]
async fn test_http_transport_body_limit_413() {
    let (_dir, state) = setup_state("http_413", false, false);
    let router = localats_mcp::build_http_router(state, None, true);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local_addr");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let body_len = localats_mcp::transport::MAX_REQUEST_BODY_BYTES + 1;
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect to test http server");
    let headers = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n",
        addr.port()
    );
    stream
        .write_all(headers.as_bytes())
        .await
        .expect("write headers");

    let chunk = vec![b'a'; 64 * 1024];
    let mut remaining = body_len;
    while remaining > 0 {
        let to_send = remaining.min(chunk.len());
        if stream.write_all(&chunk[..to_send]).await.is_err() {
            // Server may close early with 413 as soon as it checks Content-Length.
            break;
        }
        remaining -= to_send;
    }

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .await
        .expect("read http status line");
    assert!(
        status_line.contains("413"),
        "expected HTTP 413 Payload Too Large, got: {status_line:?}"
    );

    server.abort();
}

fn decode_chunked_body(raw: &str) -> String {
    let mut rest = raw;
    let mut out = String::new();
    while !rest.is_empty() {
        let Some((size_line, after_size)) = rest.split_once("\r\n") else {
            break;
        };
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_hex, 16) else {
            break;
        };
        if size == 0 {
            break;
        }
        if after_size.len() < size {
            out.push_str(after_size);
            break;
        }
        out.push_str(&after_size[..size]);
        rest = after_size[size..]
            .strip_prefix("\r\n")
            .unwrap_or(&after_size[size..]);
    }
    out
}

async fn http_post_mcp(
    addr: std::net::SocketAddr,
    bearer_token: Option<&str>,
    session_id: Option<&str>,
    body: &Value,
) -> (u16, std::collections::HashMap<String, String>, String) {
    use tokio::io::AsyncReadExt;

    let payload = serde_json::to_string(body).expect("serialize mcp request");
    let mut req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n",
        addr.port(),
        payload.len()
    );
    if let Some(token) = bearer_token {
        req.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if let Some(sid) = session_id {
        req.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(&payload);

    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect to test http server");
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write http request");

    let mut raw = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        stream.read_to_end(&mut raw),
    )
    .await
    .expect("timed out reading HTTP response")
    .expect("read http response");

    let resp = String::from_utf8(raw).expect("valid utf-8 http response");
    let (head, raw_body) = resp
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("malformed HTTP response: {resp:?}"));

    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or_else(|| panic!("invalid HTTP status line: {status_line:?}"));

    let mut headers = std::collections::HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let body_text = if is_chunked {
        decode_chunked_body(raw_body)
    } else {
        raw_body.to_string()
    };

    (status, headers, body_text)
}

fn parse_mcp_http_json(content_type: &str, body: &str) -> Value {
    if content_type
        .to_ascii_lowercase()
        .contains("text/event-stream")
    {
        let mut data_lines = Vec::new();
        for line in body.lines() {
            if let Some(data) = line.strip_prefix("data:") {
                let trimmed = data.trim();
                if !trimmed.is_empty() {
                    data_lines.push(trimmed);
                }
            }
        }
        let json_str = data_lines
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("no SSE data payload in response: {body:?}"));
        serde_json::from_str(json_str)
            .unwrap_or_else(|e| panic!("invalid JSON in SSE data {json_str:?}: {e}"))
    } else {
        serde_json::from_str(body)
            .unwrap_or_else(|e| panic!("invalid JSON HTTP response {body:?}: {e}"))
    }
}

#[tokio::test]
async fn test_http_streamable_mcp_session_e2e() {
    let (_dir, state) = setup_state("http_e2e", false, true);
    let token = "test-http-mcp-token";
    let router = localats_mcp::build_http_router(state, Some(token.to_string()), true);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local_addr");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    // 1. Missing Bearer token is rejected with 401.
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "http-e2e-test", "version": "0.1.0" }
        }
    });
    let (unauth_status, unauth_headers, _) = http_post_mcp(addr, None, None, &init_req).await;
    assert_eq!(unauth_status, 401, "missing token should return 401");
    assert!(
        unauth_headers
            .get("www-authenticate")
            .is_some_and(|v| v.to_ascii_lowercase().contains("bearer")),
        "expected WWW-Authenticate: Bearer header, got: {unauth_headers:?}"
    );

    // 2. Initialize session and capture Mcp-Session-Id.
    let (init_status, init_headers, init_body) =
        http_post_mcp(addr, Some(token), None, &init_req).await;
    assert_eq!(
        init_status, 200,
        "initialize should return 200, body: {init_body:?}"
    );
    let session_id = init_headers
        .get("mcp-session-id")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| panic!("expected Mcp-Session-Id header, got: {init_headers:?}"));
    let init_ct = init_headers
        .get("content-type")
        .map(String::as_str)
        .unwrap_or("");
    let init_json = parse_mcp_http_json(init_ct, &init_body);
    assert_eq!(init_json["jsonrpc"], "2.0");
    assert_eq!(init_json["id"], 1);
    assert_eq!(
        init_json["result"]["serverInfo"]["name"].as_str(),
        Some("localats-mcp"),
        "unexpected initialize response: {init_json}"
    );

    // 3. Send notifications/initialized.
    let (notif_status, _, notif_body) = http_post_mcp(
        addr,
        Some(token),
        Some(&session_id),
        &json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        }),
    )
    .await;
    assert!(
        matches!(notif_status, 200 | 202 | 204),
        "notifications/initialized returned {notif_status}: {notif_body:?}"
    );

    // 4. Call tools/list within the session.
    let (list_status, list_headers, list_body) = http_post_mcp(
        addr,
        Some(token),
        Some(&session_id),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
    )
    .await;
    assert_eq!(
        list_status, 200,
        "tools/list should return 200, body: {list_body:?}"
    );
    let list_ct = list_headers
        .get("content-type")
        .map(String::as_str)
        .unwrap_or("");
    let list_json = parse_mcp_http_json(list_ct, &list_body);
    assert_eq!(list_json["id"], 2);
    let tools = list_json["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("expected tools array in {list_json}"));
    assert!(tools.iter().any(|t| t["name"] == "get_overview"));
    assert!(tools.iter().any(|t| t["name"] == "search_candidates"));

    // 5. Call a read-only tool (get_overview) against seeded data.
    let (call_status, call_headers, call_body) = http_post_mcp(
        addr,
        Some(token),
        Some(&session_id),
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "get_overview",
                "arguments": {}
            }
        }),
    )
    .await;
    assert_eq!(
        call_status, 200,
        "tools/call should return 200, body: {call_body:?}"
    );
    let call_ct = call_headers
        .get("content-type")
        .map(String::as_str)
        .unwrap_or("");
    let call_json = parse_mcp_http_json(call_ct, &call_body);
    assert_eq!(call_json["id"], 3);
    assert_ne!(
        call_json["result"]["isError"].as_bool(),
        Some(true),
        "get_overview returned tool error: {call_json}"
    );
    let overview_text = call_json["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("expected text content in get_overview: {call_json}"));
    let overview_val: Value = serde_json::from_str(overview_text)
        .unwrap_or_else(|e| panic!("invalid JSON in get_overview text {overview_text:?}: {e}"));
    assert!(
        overview_val.is_object(),
        "expected get_overview JSON object, got: {overview_val}"
    );

    server.abort();
}

#[cfg(unix)]
#[test]
fn test_ingest_root_symlink_escape_rejected() {
    let dir = TempDirGuard::new("symlink_escape");
    let allowed = dir.path.join("allowed");
    let outside = dir.path.join("outside.txt");
    let inside = allowed.join("valid.txt");
    let escape_link = allowed.join("escape.txt");

    std::fs::create_dir_all(&allowed).expect("create allowed root");
    std::fs::write(&outside, "secret").expect("write outside file");
    std::fs::write(&inside, "resume").expect("write inside file");
    std::os::unix::fs::symlink(&outside, &escape_link).expect("create escape symlink");

    let db = Database::open_in_memory().expect("in-memory db");
    let state = McpState::new(db, false)
        .with_ingest_roots(vec![allowed])
        .with_require_ingest_roots(true);

    assert!(
        state
            .resolve_allowed_ingest_path(inside.to_str().unwrap())
            .is_ok(),
        "file inside ingest root should be allowed"
    );
    assert!(
        state
            .resolve_allowed_ingest_path(escape_link.to_str().unwrap())
            .is_err(),
        "symlink escaping ingest root must be rejected"
    );
}
