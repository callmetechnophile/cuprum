use hpc_contracts::{
    ContractError, HostRole, HpcJobState, MeasuredQuantity, MeasuredResourceVector,
    ResourceQuality, ResourceVector, SchedulerJobRecord,
};
use hpc_control_plane::accounting::{
    AccountingLedger, ArtifactDigestRecord, RecordAttemptProvenanceInput, RegisterWorkloadInput,
};
use hpc_control_plane::mcp::{
    load_registry_if_present, sanitize_and_bound_output, GrantMcpApprovalInput,
    LocalLabOpenPbsAdapter, McpAuthStore, McpScope, McpServer, McpServerConfig, McpUserQuota,
    RegisterMcpClientInput, MAX_MCP_TOOL_OUTPUT_BYTES,
};
use hpc_control_plane::store::ControllerStore;
use jiff::Timestamp;
use serde_json::{json, Value};
use std::io::Cursor;
use uuid::Uuid;

fn setup_test_server(
    scope: McpScope,
) -> (McpServer<LocalLabOpenPbsAdapter>, Uuid, Uuid, Timestamp) {
    let ts: Timestamp = "2026-12-21T16:00:00Z".parse().unwrap();
    let cluster_id = Uuid::new_v4();
    let node_id = Uuid::new_v4();
    let client_id = Uuid::new_v4();

    let dir = std::env::temp_dir().join(format!("cuprum_h7_mcp_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("controller.db");

    let store = ControllerStore::open(&db_path).unwrap();
    store
        .register_cluster(
            cluster_id,
            "hpc-lab",
            "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            ts,
        )
        .unwrap();
    store
        .register_node_and_token(
            cluster_id,
            node_id,
            "exec-01",
            HostRole::Execution,
            Uuid::new_v4(),
        )
        .unwrap();

    let accounting = AccountingLedger::open(&db_path).unwrap();
    let workload_id = Uuid::new_v4();
    let img = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    accounting
        .register_workload(&RegisterWorkloadInput {
            workload_id,
            cluster_id,
            submitting_user: "engineer01",
            idempotency_key: "seed-workload-0001",
            tool_id: "verilator",
            tool_version: "5.028",
            image_digest: img,
            source_revision: "git:seed",
            requested: &ResourceVector {
                cpu_cores: 2,
                memory_bytes: 2 * 1024 * 1024 * 1024,
                gpu_count: 0,
                scratch_bytes: None,
            },
            created_at: ts,
        })
        .unwrap();
    accounting
        .record_attempt_provenance(&RecordAttemptProvenanceInput {
            workload_id,
            cluster_id,
            attempt_number: 1,
            submitting_user: "engineer01",
            pbs_job_id: Some("100.cuprum-lab"),
            raw_pbs_state: Some("F"),
            normalized_state: HpcJobState::Completed,
            assigned_vnodes: &["exec-01".to_string()],
            allocated_resources: Some(&MeasuredResourceVector {
                cpu_cores: MeasuredQuantity {
                    value: Some(2),
                    quality: ResourceQuality::SchedulerConfirmed,
                    unit: "cores".into(),
                    measured_at: Some(ts),
                    source: Some("openpbs".into()),
                },
                memory_bytes: MeasuredQuantity {
                    value: Some(2 * 1024 * 1024 * 1024),
                    quality: ResourceQuality::SchedulerConfirmed,
                    unit: "bytes".into(),
                    measured_at: Some(ts),
                    source: Some("openpbs".into()),
                },
                gpu_count: MeasuredQuantity::unknown("gpus"),
            }),
            node_id: Some(node_id),
            image_ref: "ghcr.io/cuprum/verilator@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            image_digest: img,
            tool_id: "verilator",
            tool_version: "5.028",
            source_revision: "git:seed",
            artifacts: &[ArtifactDigestRecord {
                id: Uuid::new_v4(),
                relative_path: "sim/out.vcd".into(),
                sha256: "sha256:1111111111111111111111111111111111111111111111111111111111111111".into(),
                size_bytes: 64,
            }],
            exit_code: Some(0),
            cleanup_executed: true,
            started_at: ts,
            completed_at: Some(ts),
        })
        .unwrap();

    let auth = McpAuthStore::open(&db_path).unwrap();
    auth.register_client(&RegisterMcpClientInput {
        client_id,
        actor: "engineer01",
        scope,
        allowed_clusters: &[cluster_id],
        created_at: ts,
    })
    .unwrap();
    auth.set_quota(&McpUserQuota {
        actor: "engineer01".into(),
        max_cpu_cores: 8,
        max_memory_bytes: 16 * 1024 * 1024 * 1024,
        max_gpu_count: 1,
        max_concurrent_jobs: 2,
    })
    .unwrap();

    let registry_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../registry/data/electronics-tools.json");
    let registry = load_registry_if_present(Some(&registry_path));

    let server = McpServer {
        store,
        accounting,
        auth,
        scheduler: LocalLabOpenPbsAdapter::new(),
        registry,
        config: McpServerConfig {
            active_client_id: client_id,
            default_cluster_id: cluster_id,
            max_output_bytes: MAX_MCP_TOOL_OUTPUT_BYTES,
        },
    };
    (server, cluster_id, client_id, ts)
}

#[test]
fn h7_read_only_client_can_inspect_and_search_but_cannot_mutate() {
    let (server, _cluster_id, _client_id, ts) = setup_test_server(McpScope::ReadOnly);

    let init = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            ts,
        )
        .unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "cuprum-hpc-mcp");

    let list = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
            ts,
        )
        .unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "list_clusters"));
    assert!(tools
        .iter()
        .any(|t| t["name"] == "search_engineering_tools"));

    // Read-only cluster & search queries succeed
    let clusters_resp = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_clusters","arguments":{}}}),
            ts,
        )
        .unwrap();
    assert_eq!(clusters_resp["result"]["isError"], false);

    let search_resp = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search_engineering_tools","arguments":{"query":"verilator"}}}),
            ts,
        )
        .unwrap();
    let search_text = search_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(search_text.contains("verilator"));

    // Read-only caller attempting submit_workload MUST fail closed
    let mut_attempt = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"submit_workload","arguments":{
                "tool_id":"verilator",
                "image_digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "cpu_cores":2,"memory_bytes":1024,"idempotency_key":"idem-0001","approval_id":"apr-1"
            }}}),
            ts,
        )
        .unwrap();
    assert_eq!(mut_attempt["error"]["code"], -32003);

    // Raw shell tool is unconditionally rejected
    let shell_attempt = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"bash","arguments":{"cmd":"id"}}}),
            ts,
        )
        .unwrap();
    assert_eq!(shell_attempt["error"]["code"], -32601);
}

#[test]
fn h7_authorized_submit_enforces_approval_quota_policy_idempotency_and_revocation() {
    let (server, cluster_id, client_id, ts) = setup_test_server(McpScope::Submit);
    let exp: Timestamp = "2026-12-21T18:00:00Z".parse().unwrap();

    // 1. Missing approval fails
    let no_apr = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"submit_workload","arguments":{
                "tool_id":"verilator",
                "image_digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "cpu_cores":2,"memory_bytes":1048576,"idempotency_key":"h7-job-0001","approval_id":"missing"
            }}}),
            ts,
        )
        .unwrap();
    assert_eq!(no_apr["result"]["isError"], true);

    // 2. Grant approval, but exceed CPU quota (9 > 8) -> rejected
    server
        .auth
        .grant_approval(&GrantMcpApprovalInput {
            approval_id: "apr-quota-fail",
            actor: "engineer01",
            operation: "submit_workload",
            target_id: "h7-job-quota",
            approved_by: "admin01",
            expires_at: exp,
        })
        .unwrap();
    let over_quota = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"submit_workload","arguments":{
                "tool_id":"verilator",
                "image_digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "cpu_cores":9,"memory_bytes":1048576,"idempotency_key":"h7-job-quota","approval_id":"apr-quota-fail"
            }}}),
            ts,
        )
        .unwrap();
    assert_eq!(over_quota["result"]["isError"], true);
    assert!(over_quota["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("quota exceeded"));

    // 3. Unpinned tag or forbidden mount rejected
    let unpinned = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"validate_workload_request","arguments":{
                "tool_id":"verilator",
                "image_digest":"latest",
                "cpu_cores":2,"memory_bytes":1048576
            }}}),
            ts,
        )
        .unwrap();
    assert_eq!(unpinned["result"]["isError"], true);

    let bad_mount = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"validate_workload_request","arguments":{
                "tool_id":"verilator",
                "image_digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "cpu_cores":2,"memory_bytes":1048576,
                "mounts":[{"host_path":"/etc/shadow","container_path":"/secret","read_only":true}]
            }}}),
            ts,
        )
        .unwrap();
    assert_eq!(bad_mount["result"]["isError"], true);

    // 4. Valid approved submission succeeds + idempotent replay returns same PBS job
    server
        .auth
        .grant_approval(&GrantMcpApprovalInput {
            approval_id: "apr-valid-1",
            actor: "engineer01",
            operation: "submit_workload",
            target_id: "h7-job-ok-01",
            approved_by: "admin01",
            expires_at: exp,
        })
        .unwrap();
    let ok_sub = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"submit_workload","arguments":{
                "cluster_id": cluster_id,
                "tool_id":"verilator",
                "image_digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "cpu_cores":4,"memory_bytes":2097152,"idempotency_key":"h7-job-ok-01","approval_id":"apr-valid-1"
            }}}),
            ts,
        )
        .unwrap();
    assert_eq!(ok_sub["result"]["isError"], false);
    let body: Value =
        serde_json::from_str(ok_sub["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["pbs_job_id"], "1.cuprum-lab");
    assert_eq!(body["idempotent_replay"], false);

    let replay_sub = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"submit_workload","arguments":{
                "cluster_id": cluster_id,
                "tool_id":"verilator",
                "image_digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "cpu_cores":4,"memory_bytes":2097152,"idempotency_key":"h7-job-ok-01","approval_id":"apr-valid-1"
            }}}),
            ts,
        )
        .unwrap();
    let replay_body: Value =
        serde_json::from_str(replay_sub["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(replay_body["idempotent_replay"], true);
    assert_eq!(replay_body["pbs_job_id"], "1.cuprum-lab");

    // 5. Revoked client immediately blocked
    server
        .auth
        .revoke_client(client_id, "compromised session", ts)
        .unwrap();
    let revoked_call = server
        .handle_jsonrpc(
            &json!({"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"list_clusters","arguments":{}}}),
            ts,
        )
        .unwrap();
    assert_eq!(revoked_call["error"]["code"], -32001);

    // Audit trail persisted all events
    let audits = server
        .store
        .list_audit_events(Some(cluster_id), 20)
        .unwrap();
    assert!(audits
        .iter()
        .any(|a| a.event_type == "mcp_workload_submitted"));
    assert!(audits.iter().any(|a| a.event_type == "mcp_auth_denied"));
}

#[test]
fn h7_secret_redaction_output_bounding_and_both_stdio_framings() {
    let secret_payload = json!({
        "oauth_token": "ya29.super-secret-oauth-token-123",
        "client_secret": "GOCSPX-topsecret999",
        "pem": "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQ==\n-----END PRIVATE KEY-----",
        "safe": "hello",
        "padding": "x".repeat(5000)
    });
    let (bounded, truncated) = sanitize_and_bound_output(&secret_payload, 1024);
    assert!(truncated);
    assert!(bounded.len() <= 1024);
    assert!(!bounded.contains("ya29.super-secret"));
    assert!(!bounded.contains("GOCSPX-topsecret"));
    assert!(!bounded.contains("MIIEvQIBADANBg"));

    let (server, _cid, _client_id, _ts) = setup_test_server(McpScope::ReadOnly);

    // Test Content-Length framing (Client A style)
    let req1 = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let lsp_frame = format!("Content-Length: {}\r\n\r\n{}", req1.len(), req1);
    let mut out1 = Vec::new();
    server
        .serve_stdio(Cursor::new(lsp_frame.as_bytes()), &mut out1)
        .unwrap();
    let out1_s = String::from_utf8(out1).unwrap();
    assert!(out1_s.starts_with("Content-Length: "));
    assert!(out1_s.contains("cuprum-hpc-mcp"));

    // Test newline-delimited JSON-RPC framing (Client B style)
    let ndjson = format!("{req1}\n");
    let mut out2 = Vec::new();
    server
        .serve_stdio(Cursor::new(ndjson.as_bytes()), &mut out2)
        .unwrap();
    let out2_s = String::from_utf8(out2).unwrap();
    let parsed: Value = serde_json::from_str(out2_s.trim()).unwrap();
    assert_eq!(parsed["result"]["serverInfo"]["name"], "cuprum-hpc-mcp");

    // Suppress unused import warnings across H0 contract helpers if any
    let _: Result<SchedulerJobRecord, ContractError> =
        Err(ContractError::Scheduler("unused".into()));
}
