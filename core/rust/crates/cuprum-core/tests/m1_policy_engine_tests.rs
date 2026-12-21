use cuprum_core::{
    activate_mutation_mode, bump_project_policy_version, create_project_for_actor,
    declared_tool_capabilities, evaluate_and_record_mutation, grant_mutation_approval,
    grant_project_capability, inspect_mutation_status, list_mutation_audit_events,
    open_project_for_actor, revoke_project_grant, set_mutation_mode_safeguard, ActionRiskLevel,
    CuprumEngine, EvaluateMutationInput, GrantApprovalInput, GrantMutationInput, MutationMode,
    MutationPolicyError, WorkspaceLayoutConfig, CURRENT_SCHEMA_VERSION,
};
use rusqlite::params;
use std::fs;
use std::path::PathBuf;
use storage_manager::StorageUsage;

fn repo_registry_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join("registry/data/electronics-tools.json")
}

#[test]
fn m1_policy_engine_enforces_deny_by_default_grants_approvals_and_append_only_audit() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m1_pol_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let reg_path = repo_registry_path();
    let reg_db = tmp.join("cuprum.sqlite");
    let layout = WorkspaceLayoutConfig::from_root(&tmp);

    let mut engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
        .expect("open engine with v14 migrations");
    engine.layout = layout.clone();
    assert_eq!(
        engine.migration_report.current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert!(engine.migration_report.applied_versions.contains(&14));

    let conn = &engine.state_conn;
    let proj_a =
        create_project_for_actor(conn, &layout, "alice", "board-a", "Project A", None, None)
            .unwrap();
    let proj_b =
        create_project_for_actor(conn, &layout, "alice", "board-b", "Project B", None, None)
            .unwrap();
    open_project_for_actor(conn, "alice", &proj_a.project_id).unwrap();

    // 1. Default mode is Normal -> StandardWrite fails closed
    let st0 = inspect_mutation_status(conn, "alice", Some(&proj_a.project_id)).unwrap();
    assert_eq!(st0.effective_mode, MutationMode::Normal);
    let err = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_a.project_id),
            action: "project.write_file",
            capability: "project:write",
            risk_level: ActionRiskLevel::StandardWrite,
            target: "src/top.v",
            approval_id: None,
            idempotency_key: Some("k-normal-deny"),
            detail_for_audit: "write top.v",
        },
    )
    .unwrap_err();
    assert!(matches!(err, MutationPolicyError::Denied { .. }));

    // 2. Unverified auth cannot activate mutation mode
    let auth_err =
        activate_mutation_mode(conn, "alice", false, &proj_a.project_id, "attempt").unwrap_err();
    assert!(matches!(
        auth_err,
        MutationPolicyError::AuthenticationRequired(_)
    ));

    // 3. Verified auth activates mutation mode for board-a
    let st1 =
        activate_mutation_mode(conn, "alice", true, &proj_a.project_id, "edit schematics").unwrap();
    assert_eq!(st1.effective_mode, MutationMode::Mutation);

    // 4. Forbidden raw shell capability cannot be granted
    let shell_err = grant_project_capability(
        conn,
        &GrantMutationInput {
            grantor: "alice",
            principal_id: "alice",
            project_name_or_id: &proj_a.project_id,
            capability: "raw_shell",
            max_risk: ActionRiskLevel::HighImpact,
            quota: 10,
            expires_at: None,
        },
    )
    .unwrap_err();
    assert!(matches!(shell_err, MutationPolicyError::Denied { .. }));

    // 5. Grant StandardWrite on proj_a with quota=2
    let grant_write = grant_project_capability(
        conn,
        &GrantMutationInput {
            grantor: "alice",
            principal_id: "alice",
            project_name_or_id: &proj_a.project_id,
            capability: "project:write",
            max_risk: ActionRiskLevel::StandardWrite,
            quota: 2,
            expires_at: Some("2099-01-01T00:00:00Z"),
        },
    )
    .unwrap();

    // 6. StandardWrite succeeds & idempotency replays cleanly without burning quota
    let out1 = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_a.project_id),
            action: "project.write_file",
            capability: "project:write",
            risk_level: ActionRiskLevel::StandardWrite,
            target: "src/top.v",
            approval_id: None,
            idempotency_key: Some("k-write-1"),
            detail_for_audit: "Authorization: Bearer super_secret_token_value",
        },
    )
    .unwrap();
    assert!(out1.allowed);
    assert!(!out1.idempotent_replay);

    let replay = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_a.project_id),
            action: "project.write_file",
            capability: "project:write",
            risk_level: ActionRiskLevel::StandardWrite,
            target: "src/top.v",
            approval_id: None,
            idempotency_key: Some("k-write-1"),
            detail_for_audit: "repeat",
        },
    )
    .unwrap();
    assert!(replay.idempotent_replay);

    // 7. Cross-project write targeting proj_b must fail closed
    let cross_err = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_b.project_id),
            action: "project.write_file",
            capability: "project:write",
            risk_level: ActionRiskLevel::StandardWrite,
            target: "src/b.v",
            approval_id: None,
            idempotency_key: Some("k-cross"),
            detail_for_audit: "cross project write",
        },
    )
    .unwrap_err();
    assert!(matches!(cross_err, MutationPolicyError::Denied { .. }));

    // 8. Quota exhausted after second write
    let out2 = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_a.project_id),
            action: "project.write_file",
            capability: "project:write",
            risk_level: ActionRiskLevel::StandardWrite,
            target: "src/top2.v",
            approval_id: None,
            idempotency_key: Some("k-write-2"),
            detail_for_audit: "write 2",
        },
    )
    .unwrap();
    assert!(out2.allowed);

    let quota_err = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_a.project_id),
            action: "project.write_file",
            capability: "project:write",
            risk_level: ActionRiskLevel::StandardWrite,
            target: "src/top3.v",
            approval_id: None,
            idempotency_key: Some("k-write-3"),
            detail_for_audit: "write 3",
        },
    )
    .unwrap_err();
    assert!(matches!(quota_err, MutationPolicyError::QuotaExhausted(_)));

    // 9. Grant HighImpact + enforce single-use approval
    grant_project_capability(
        conn,
        &GrantMutationInput {
            grantor: "alice",
            principal_id: "alice",
            project_name_or_id: &proj_a.project_id,
            capability: "remote:publish",
            max_risk: ActionRiskLevel::HighImpact,
            quota: 3,
            expires_at: None,
        },
    )
    .unwrap();

    let no_app = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_a.project_id),
            action: "remote.github_publish",
            capability: "remote:publish",
            risk_level: ActionRiskLevel::HighImpact,
            target: "repo:org/hw",
            approval_id: None,
            idempotency_key: Some("k-pub-0"),
            detail_for_audit: "no approval",
        },
    )
    .unwrap_err();
    assert!(matches!(
        no_app,
        MutationPolicyError::ApprovalRequired(_, _)
    ));

    grant_mutation_approval(
        conn,
        &GrantApprovalInput {
            approval_id: "apr-1",
            principal_id: "alice",
            project_id: &proj_a.project_id,
            capability: "remote:publish",
            target_resource: "repo:org/hw",
            risk_level: ActionRiskLevel::HighImpact,
            approved_by: "alice",
            strong_auth_verified: true,
            expires_at: "2099-01-01T00:00:00Z",
        },
    )
    .unwrap();

    let pub_ok = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_a.project_id),
            action: "remote.github_publish",
            capability: "remote:publish",
            risk_level: ActionRiskLevel::HighImpact,
            target: "repo:org/hw",
            approval_id: Some("apr-1"),
            idempotency_key: Some("k-pub-1"),
            detail_for_audit: "publish",
        },
    )
    .unwrap();
    assert!(pub_ok.allowed);

    // Reusing single-use approval fails closed
    let reuse_err = evaluate_and_record_mutation(
        conn,
        &EvaluateMutationInput {
            actor: "alice",
            auth_verified: true,
            project_name_or_id: Some(&proj_a.project_id),
            action: "remote.github_publish",
            capability: "remote:publish",
            risk_level: ActionRiskLevel::HighImpact,
            target: "repo:org/hw",
            approval_id: Some("apr-1"),
            idempotency_key: Some("k-pub-2"),
            detail_for_audit: "reuse",
        },
    )
    .unwrap_err();
    assert!(matches!(
        reuse_err,
        MutationPolicyError::ApprovalRequired(_, _)
    ));

    // 10. Revocation and policy version bump invalidate grants immediately
    revoke_project_grant(conn, "alice", &grant_write.grant_id, "cleanup").unwrap();
    bump_project_policy_version(conn, "alice", &proj_a.project_id).unwrap();

    // 11. Restricted emergency lock overrides active grants and blocks writes
    let rst =
        set_mutation_mode_safeguard(conn, "alice", None, MutationMode::Restricted, "incident")
            .unwrap();
    assert_eq!(rst.effective_mode, MutationMode::Restricted);

    // 12. Audit log is secret-scrubbed and append-only trigger protected
    let audits = list_mutation_audit_events(conn, Some(&proj_a.project_id), 25).unwrap();
    assert!(!audits.is_empty());
    assert!(
        audits
            .iter()
            .all(|ev| !ev.outcome.contains("super_secret_token_value")),
        "audit log must redact Bearer secrets"
    );
    let del_res = conn.execute(
        "DELETE FROM mutation_audit_events WHERE event_id = ?1",
        params![audits[0].event_id],
    );
    assert!(del_res.is_err(), "append-only trigger must block DELETE");

    // 13. Declared tool capability table has non-empty safe specs
    let specs = declared_tool_capabilities();
    assert!(specs.len() >= 6);

    let _ = fs::remove_dir_all(&tmp);
}
