use cuprum_core::{
    activate_mutation_mode, add_connected_account, create_project_for_actor,
    disconnect_connected_account, execute_github_publish, generate_pkce_challenge,
    grant_mutation_approval, grant_project_capability, list_connected_accounts,
    reauthenticate_or_replace_credential, select_default_connected_account, sync_accounts_to_graph,
    validate_account_for_operation, AccountIntegrationError, ActionRiskLevel, AuthFlowKind,
    ConnectAccountInput, CuprumEngine, GitHubPublishRequest, GrantApprovalInput,
    GrantMutationInput, GraphContextBackend, GraphEntityKind, IntegrationProvider,
    SqliteGraphContextStore, WorkspaceLayoutConfig, CURRENT_SCHEMA_VERSION,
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
fn m5_connected_accounts_pkce_scopes_switch_publish_and_redaction() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m5_acc_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let reg_path = repo_registry_path();
    let reg_db = tmp.join("cuprum.sqlite");
    let layout = WorkspaceLayoutConfig::from_root(&tmp);
    let ks = MasterKeyStore::open(tmp.join("keys"), "alice", KeystorePolicy::InMemoryTest);

    let mut engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
        .expect("open engine with v18 migrations");
    engine.layout = layout.clone();
    assert_eq!(
        engine.migration_report.current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert!(engine.migration_report.applied_versions.contains(&18));

    let conn = &engine.state_conn;
    let proj = create_project_for_actor(conn, &layout, "alice", "open-silicon", "ASIC", None, None)
        .unwrap();

    // 1. Unsupported provider rejected cleanly
    assert!(matches!(
        IntegrationProvider::parse("bitbucket_unknown"),
        Err(AccountIntegrationError::UnsupportedProvider(_))
    ));

    // 2. PKCE S256 generation produces valid unpadded verifier/challenge
    let pkce = generate_pkce_challenge();
    assert_eq!(pkce.method, "S256");
    assert!(!pkce.code_verifier.contains('='));
    assert!(!pkce.code_challenge.contains('='));

    // 3. Connect multiple GitHub accounts without exposing tokens or conflating defaults
    let tok_a = "ghp_secretTokenAccountA_1234";
    let tok_b = "ghp_secretTokenAccountB_5678";
    let acc_a = add_connected_account(
        conn,
        &ks,
        &ConnectAccountInput {
            actor: "alice",
            provider: IntegrationProvider::GitHub,
            account_label: "personal-gh",
            external_subject: "alice-personal",
            auth_flow: AuthFlowKind::OAuthPkce,
            scopes: vec!["read:user".into()],
            raw_credential: tok_a,
            expires_at: Some("2099-01-01T00:00:00Z"),
            make_default: true,
        },
    )
    .unwrap();
    let acc_b = add_connected_account(
        conn,
        &ks,
        &ConnectAccountInput {
            actor: "alice",
            provider: IntegrationProvider::GitHub,
            account_label: "org-gh",
            external_subject: "alice-org",
            auth_flow: AuthFlowKind::OAuthPkce,
            scopes: vec!["repo".into(), "public_repo".into()],
            raw_credential: tok_b,
            expires_at: Some("2000-01-01T00:00:00Z"),
            make_default: false,
        },
    )
    .unwrap();
    let listed = list_connected_accounts(conn, "alice", Some(IntegrationProvider::GitHub)).unwrap();
    assert_eq!(listed.len(), 2);
    assert!(!serde_json::to_string(&listed).unwrap().contains(tok_a));
    assert!(!serde_json::to_string(&listed).unwrap().contains(tok_b));

    // 4. Scope insufficiency fails closed on acc_a (`repo` absent)
    let err_scope =
        validate_account_for_operation(conn, &ks, "alice", &acc_a.account_id, &["repo"])
            .unwrap_err();
    assert!(matches!(
        err_scope,
        AccountIntegrationError::InsufficientScope { .. }
    ));

    // 5. Expired credential fails closed on acc_b, succeeds after reauth/replace
    let err_exp = validate_account_for_operation(conn, &ks, "alice", &acc_b.account_id, &["repo"])
        .unwrap_err();
    assert!(matches!(
        err_exp,
        AccountIntegrationError::AccountUnavailable(_)
    ));

    let tok_b_new = "ghp_reauthenticatedNew_9999";
    let reauthed = reauthenticate_or_replace_credential(
        conn,
        &ks,
        "alice",
        &acc_b.account_id,
        tok_b_new,
        None,
        Some("2099-01-01T00:00:00Z"),
    )
    .unwrap();
    assert_eq!(reauthed.masked_preview, "ghp_...9999");

    // 6. Account default switching selects acc_b cleanly
    let switched = select_default_connected_account(conn, "alice", &acc_b.account_id).unwrap();
    assert!(switched.is_default);

    // 7. GitHub publish requires explicit confirmation AND M1 HighImpact approval
    let no_conf = execute_github_publish(
        conn,
        &ks,
        &GitHubPublishRequest {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: &proj.project_id,
            account_id: None,
            owner: "alice-org",
            repo: "rtl-asic",
            visibility: "private",
            branch: "main",
            approval_id: Some("apr-gh-1"),
            idempotency_key: Some("k-gh-1"),
            confirmed: false,
        },
    )
    .unwrap_err();
    assert!(matches!(
        no_conf,
        AccountIntegrationError::ConfirmationRequired(_)
    ));

    activate_mutation_mode(conn, "alice", true, &proj.project_id, "publish flow").unwrap();
    grant_project_capability(
        conn,
        &GrantMutationInput {
            grantor: "alice",
            principal_id: "alice",
            project_name_or_id: &proj.project_id,
            capability: "remote:publish",
            max_risk: ActionRiskLevel::HighImpact,
            quota: 3,
            expires_at: None,
        },
    )
    .unwrap();
    grant_mutation_approval(
        conn,
        &GrantApprovalInput {
            approval_id: "apr-gh-1",
            principal_id: "alice",
            project_id: &proj.project_id,
            capability: "remote:publish",
            target_resource: "github:alice-org/rtl-asic:main",
            risk_level: ActionRiskLevel::HighImpact,
            approved_by: "alice",
            strong_auth_verified: true,
            expires_at: "2099-01-01T00:00:00Z",
        },
    )
    .unwrap();

    let pub_ok = execute_github_publish(
        conn,
        &ks,
        &GitHubPublishRequest {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: &proj.project_id,
            account_id: None,
            owner: "alice-org",
            repo: "rtl-asic",
            visibility: "private",
            branch: "main",
            approval_id: Some("apr-gh-1"),
            idempotency_key: Some("k-gh-1"),
            confirmed: true,
        },
    )
    .unwrap();
    assert!(pub_ok.published);
    assert_eq!(
        pub_ok.remote_ref,
        "https://github.com/alice-org/rtl-asic#main"
    );

    // 8. M2 graph reference sync stores ZERO tokens or secrets
    let synced = sync_accounts_to_graph(conn, "alice", &proj.project_id).unwrap();
    assert_eq!(synced, 2);
    let gstore = SqliteGraphContextStore::new(conn);
    let g_nodes = gstore
        .query_nodes(
            "alice",
            Some(&proj.project_id),
            Some(GraphEntityKind::User),
            None,
            false,
            20,
        )
        .unwrap();
    let g_json = serde_json::to_string(&g_nodes).unwrap();
    assert!(!g_json.contains(tok_a));
    assert!(!g_json.contains(tok_b_new));

    // 9. Disconnect clears envelope and blocks subsequent use
    disconnect_connected_account(conn, "alice", &acc_a.account_id).unwrap();
    let err_disc =
        validate_account_for_operation(conn, &ks, "alice", &acc_a.account_id, &[]).unwrap_err();
    assert!(matches!(
        err_disc,
        AccountIntegrationError::AccountUnavailable(_)
    ));

    let _ = fs::remove_dir_all(&tmp);
}
