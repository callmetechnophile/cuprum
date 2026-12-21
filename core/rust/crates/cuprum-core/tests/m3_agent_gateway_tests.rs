use cuprum_core::{
    activate_mutation_mode, add_agent_credential, cancel_agent_session, create_agent_session,
    create_project_for_actor, get_effective_agent_preference, grant_project_capability,
    invoke_agent_session, list_agent_credentials, list_agent_provenance, mask_secret_preview,
    open_project_for_actor, revoke_agent_credential, rotate_agent_credential, set_agent_preference,
    validate_agent_credential, ActionRiskLevel, AgentGatewayError, CancellationHandle,
    CuprumEngine, FactKind, GrantMutationInput, GraphContextBackend, GraphEntityKind,
    InvokeAgentSessionInput, MockBehavior, MockProviderAdapter, ProviderKind,
    SetAgentPreferenceInput, SqliteGraphContextStore, TypedAgentToolCall, UpsertGraphNodeInput,
    WorkspaceLayoutConfig, CURRENT_SCHEMA_VERSION,
};
use security_manager::{KeystorePolicy, MasterKeyStore};
use std::fs;
use std::path::PathBuf;
use storage_manager::StorageUsage;

fn repo_registry_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join("registry/data/electronics-tools.json")
}

#[test]
fn m3_agent_gateway_encryption_isolation_policy_and_failure_modes() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m3_agt_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let reg_path = repo_registry_path();
    let reg_db = tmp.join("cuprum.sqlite");
    let layout = WorkspaceLayoutConfig::from_root(&tmp);
    let ks = MasterKeyStore::open(tmp.join("keys"), "alice", KeystorePolicy::InMemoryTest);

    let mut engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
        .expect("open engine with v16 migrations");
    engine.layout = layout.clone();
    assert_eq!(
        engine.migration_report.current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert!(engine.migration_report.applied_versions.contains(&16));

    let conn = &engine.state_conn;
    let proj_a =
        create_project_for_actor(conn, &layout, "alice", "chip-a", "Chip A", None, None).unwrap();
    let proj_b =
        create_project_for_actor(conn, &layout, "bob", "chip-b", "Chip B", None, None).unwrap();
    open_project_for_actor(conn, "alice", &proj_a.project_id).unwrap();

    // Seed distinct M2 nodes in Project A and Project B
    let gstore = SqliteGraphContextStore::new(conn);
    gstore
        .upsert_node(
            "alice",
            &proj_a.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Module,
                external_key: "alice_alu",
                label: "Alice ALU Core",
                fact_kind: FactKind::Observed,
                provenance_source: "test",
                provenance_record_id: "a1",
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: None,
            },
        )
        .unwrap();
    gstore
        .upsert_node(
            "bob",
            &proj_b.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Module,
                external_key: "bob_secret",
                label: "Bob Secret Crypto Block",
                fact_kind: FactKind::Observed,
                provenance_source: "test",
                provenance_record_id: "b1",
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: None,
            },
        )
        .unwrap();

    // 1. Add credential -> encrypted at rest, masked preview only, zero plaintext in DB
    let raw_secret_1 = "sk-cuprum-secret-key-987654321";
    assert_eq!(mask_secret_preview(raw_secret_1), "sk-c...4321");
    let cred1 = add_agent_credential(
        conn,
        &ks,
        "alice",
        ProviderKind::MockTest,
        "primary",
        raw_secret_1,
        None,
    )
    .unwrap();
    assert_eq!(cred1.masked_preview, "sk-c...4321");
    let stored_blob: String = conn
        .query_row(
            "SELECT encrypted_envelope_json FROM agent_credentials WHERE credential_id = ?1",
            rusqlite::params![cred1.credential_id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!stored_blob.contains(raw_secret_1));

    // Validate & rotate -> old credential becomes revoked
    let mock_ok = MockProviderAdapter::new(
        ProviderKind::MockTest,
        MockBehavior::Success {
            reply: "ok".into(),
            tool_calls: Vec::new(),
        },
    );
    let val1 = validate_agent_credential(conn, &ks, "alice", &cred1.credential_id, Some(&mock_ok))
        .unwrap();
    assert!(val1.validated_at.is_some());

    let raw_secret_2 = "sk-cuprum-rotated-key-11223344";
    let cred2 =
        rotate_agent_credential(conn, &ks, "alice", &cred1.credential_id, raw_secret_2, None)
            .unwrap();
    assert_eq!(
        cred2.rotated_from_id.as_deref(),
        Some(cred1.credential_id.as_str())
    );

    let creds = list_agent_credentials(conn, "alice", Some(ProviderKind::MockTest)).unwrap();
    assert_eq!(creds.len(), 2);

    // Using revoked cred1 must fail closed
    let err_revoked = create_agent_session(
        conn,
        &ks,
        "alice",
        Some(&proj_a.project_id),
        ProviderKind::MockTest,
        "mock-gpt",
        &cred1.credential_id,
    )
    .unwrap_err();
    assert!(matches!(err_revoked, AgentGatewayError::AccessDenied(_)));

    // 2. Per-project preference & restriction enforcement
    set_agent_preference(
        conn,
        &SetAgentPreferenceInput {
            actor: "alice",
            project_name_or_id: Some(&proj_a.project_id),
            provider: ProviderKind::MockTest,
            model_id: "mock-gpt",
            credential_id: Some(&cred2.credential_id),
            allowed_providers: vec!["mock_test".into()],
            allowed_models: vec!["mock-gpt".into()],
            max_output_tokens: 1024,
        },
    )
    .unwrap();
    let pref = get_effective_agent_preference(conn, "alice", Some(&proj_a.project_id))
        .unwrap()
        .unwrap();
    assert_eq!(pref.model_id, "mock-gpt");

    // Disallowed model must fail closed
    let blocked_model = create_agent_session(
        conn,
        &ks,
        "alice",
        Some(&proj_a.project_id),
        ProviderKind::MockTest,
        "unapproved-model",
        &cred2.credential_id,
    )
    .unwrap_err();
    assert!(matches!(blocked_model, AgentGatewayError::AccessDenied(_)));

    // 3. Tool authorization through M1 & forbidden shell blocking + M2 context isolation
    activate_mutation_mode(conn, "alice", true, &proj_a.project_id, "agent write check").unwrap();
    grant_project_capability(
        conn,
        &GrantMutationInput {
            grantor: "alice",
            principal_id: "alice",
            project_name_or_id: &proj_a.project_id,
            capability: "project:write",
            max_risk: ActionRiskLevel::StandardWrite,
            quota: 5,
            expires_at: None,
        },
    )
    .unwrap();

    let sess = create_agent_session(
        conn,
        &ks,
        "alice",
        Some(&proj_a.project_id),
        ProviderKind::MockTest,
        "mock-gpt",
        &cred2.credential_id,
    )
    .unwrap();

    let mock_tools = MockProviderAdapter::new(
        ProviderKind::MockTest,
        MockBehavior::Success {
            reply: "analyzed project".into(),
            tool_calls: vec![
                TypedAgentToolCall {
                    tool_or_op: "project.write_file".into(),
                    capability: "project:write".into(),
                    risk_level: ActionRiskLevel::StandardWrite,
                    target: "rtl/top.v".into(),
                    idempotency_key: Some("m3-tc-1".into()),
                    approval_id: None,
                },
                TypedAgentToolCall {
                    tool_or_op: "raw_shell".into(),
                    capability: "shell_exec".into(),
                    risk_level: ActionRiskLevel::HighImpact,
                    target: "/bin/sh".into(),
                    idempotency_key: None,
                    approval_id: None,
                },
            ],
        },
    );
    let cancel = CancellationHandle::new();
    let res = invoke_agent_session(
        conn,
        &ks,
        &mock_tools,
        &InvokeAgentSessionInput {
            actor: "alice",
            session_id: &sess.session_id,
            prompt: "Summarize project ALU",
            max_context_nodes: 10,
            timeout_ms: 5_000,
            max_retries: 2,
            auth_verified: true,
        },
        &cancel,
    )
    .unwrap();
    assert_eq!(res.tool_outcomes.len(), 2);
    assert!(res.tool_outcomes[0].allowed);
    assert!(!res.tool_outcomes[1].allowed);
    // Ensure Bob's secret node is NOT in Alice's context_node_ids
    let bob_nodes = gstore
        .query_nodes("bob", Some(&proj_b.project_id), None, None, false, 10)
        .unwrap();
    assert!(!res.context_node_ids.contains(&bob_nodes[0].node_id));

    // 4. Failure mode tests: Rate limit retry recovery, timeout, malformed output, cancellation
    let mock_retry = MockProviderAdapter::new(
        ProviderKind::MockTest,
        MockBehavior::RateLimitedNTimes {
            failures: 1,
            eventual_reply: "recovered-after-429".into(),
        },
    );
    let res_retry = invoke_agent_session(
        conn,
        &ks,
        &mock_retry,
        &InvokeAgentSessionInput {
            actor: "alice",
            session_id: &sess.session_id,
            prompt: "Retry check",
            max_context_nodes: 5,
            timeout_ms: 5_000,
            max_retries: 3,
            auth_verified: true,
        },
        &cancel,
    )
    .unwrap();
    assert!(res_retry.message_text.contains("recovered-after-429"));

    let mock_timeout = MockProviderAdapter::new(ProviderKind::MockTest, MockBehavior::Timeout);
    let err_to = invoke_agent_session(
        conn,
        &ks,
        &mock_timeout,
        &InvokeAgentSessionInput {
            actor: "alice",
            session_id: &sess.session_id,
            prompt: "Timeout",
            max_context_nodes: 5,
            timeout_ms: 250,
            max_retries: 2,
            auth_verified: true,
        },
        &cancel,
    )
    .unwrap_err();
    assert!(matches!(
        err_to,
        AgentGatewayError::ProviderFailure { ref kind, .. } if kind == "timeout"
    ));

    let mock_malformed =
        MockProviderAdapter::new(ProviderKind::MockTest, MockBehavior::MalformedOutput);
    let err_mal = invoke_agent_session(
        conn,
        &ks,
        &mock_malformed,
        &InvokeAgentSessionInput {
            actor: "alice",
            session_id: &sess.session_id,
            prompt: "Malformed",
            max_context_nodes: 5,
            timeout_ms: 1_000,
            max_retries: 2,
            auth_verified: true,
        },
        &cancel,
    )
    .unwrap_err();
    assert!(matches!(
        err_mal,
        AgentGatewayError::ProviderFailure { ref kind, .. } if kind == "malformed_output"
    ));

    let mock_cancel =
        MockProviderAdapter::new(ProviderKind::MockTest, MockBehavior::CancelMidFlight);
    let cancel2 = CancellationHandle::new();
    let err_can = invoke_agent_session(
        conn,
        &ks,
        &mock_cancel,
        &InvokeAgentSessionInput {
            actor: "alice",
            session_id: &sess.session_id,
            prompt: "Cancel",
            max_context_nodes: 5,
            timeout_ms: 1_000,
            max_retries: 2,
            auth_verified: true,
        },
        &cancel2,
    )
    .unwrap_err();
    assert!(matches!(err_can, AgentGatewayError::Cancelled));

    // Session DB cancel & revoke check + provenance log verification
    cancel_agent_session(conn, "alice", &sess.session_id).unwrap();
    revoke_agent_credential(conn, "alice", &cred2.credential_id).unwrap();
    let logs = list_agent_provenance(conn, "alice", Some(&proj_a.project_id), 20).unwrap();
    assert!(logs.len() >= 4);
    let serialized_logs = serde_json::to_string(&logs).unwrap();
    assert!(!serialized_logs.contains(raw_secret_1));
    assert!(!serialized_logs.contains(raw_secret_2));

    let _ = fs::remove_dir_all(&tmp);
}
