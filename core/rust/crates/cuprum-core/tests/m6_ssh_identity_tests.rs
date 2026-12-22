use cuprum_core::{
    cleanup_expired_ssh_sessions, create_project_for_actor, list_ssh_audit_events,
    open_ssh_session, register_cuprum_identity, register_ssh_host_profile, revoke_cuprum_identity,
    set_ssh_user_mapping, transition_ssh_session, CuprumEngine, OpenSshSessionInput,
    SshCredentialMode, SshIdentityError, SshUserMappingInput, WorkspaceLayoutConfig,
    CURRENT_SCHEMA_VERSION, REMOTE_SSH_PROTOCOL_VERSION, SSH_CONNECTIVITY_MODE,
};
use std::fs;
use std::path::PathBuf;
use storage_manager::StorageUsage;

fn repo_registry_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join("registry/data/electronics-tools.json")
}

#[test]
fn m6_ssh_identity_host_key_mapping_expiry_and_audit() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m6_ssh_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let reg_path = repo_registry_path();
    let reg_db = tmp.join("cuprum.sqlite");
    let layout = WorkspaceLayoutConfig::from_root(&tmp);

    let mut engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
        .expect("open engine with v19 migrations");
    engine.layout = layout.clone();
    assert_eq!(
        engine.migration_report.current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert!(engine.migration_report.applied_versions.contains(&19));

    let conn = &engine.state_conn;
    let proj =
        create_project_for_actor(conn, &layout, "os_alice", "rtl-cluster", "ASIC", None, None)
            .unwrap();

    // 1. Register immutable identities
    let id_alice =
        register_cuprum_identity(conn, "alice", "os_alice", "local_os_actor", None).unwrap();
    let id_bob = register_cuprum_identity(conn, "bob", "os_bob", "local_os_actor", None).unwrap();
    assert!(id_alice.cuprum_user_id.starts_with("cuid_"));

    // Duplicate username rejected
    assert!(matches!(
        register_cuprum_identity(conn, "alice", "os_other", "local_os_actor", None),
        Err(SshIdentityError::InvalidInput(_))
    ));

    // 2. Register pinned host profile & test unsafe option/injection rejection
    let fp = "SHA256:47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU";
    register_ssh_host_profile(
        conn,
        "hpc-login",
        "login.hpc.internal",
        22,
        fp,
        vec!["project:read".into()],
    )
    .unwrap();
    assert!(matches!(
        register_ssh_host_profile(conn, "-oProxyCommand=evil", "bad", 22, fp, vec![]),
        Err(SshIdentityError::InvalidInput(_))
    ));

    // 3. Reject root mapping, username-as-secret mapping, and cross-user shared OS user
    assert!(matches!(
        set_ssh_user_mapping(
            conn,
            &SshUserMappingInput {
                username_or_id: "alice",
                profile_name: "hpc-login",
                remote_os_user: "root",
                credential_mode: SshCredentialMode::SshAgent,
                credential_ref: "agent://key1",
                quota_max_sessions: 4,
                expires_at: None,
            },
        ),
        Err(SshIdentityError::AccessDenied(_))
    ));
    assert!(matches!(
        set_ssh_user_mapping(
            conn,
            &SshUserMappingInput {
                username_or_id: "alice",
                profile_name: "hpc-login",
                remote_os_user: "u_alice",
                credential_mode: SshCredentialMode::SshAgent,
                credential_ref: "alice",
                quota_max_sessions: 4,
                expires_at: None,
            },
        ),
        Err(SshIdentityError::InvalidInput(_))
    ));

    set_ssh_user_mapping(
        conn,
        &SshUserMappingInput {
            username_or_id: "alice",
            profile_name: "hpc-login",
            remote_os_user: "hpc_alice",
            credential_mode: SshCredentialMode::ShortLivedCert,
            credential_ref: "cert://alice-ed25519",
            quota_max_sessions: 2,
            expires_at: Some("2099-01-01T00:00:00Z"),
        },
    )
    .unwrap();

    // Sharing `hpc_alice` with Bob must fail closed
    assert!(matches!(
        set_ssh_user_mapping(
            conn,
            &SshUserMappingInput {
                username_or_id: &id_bob.cuprum_user_id,
                profile_name: "hpc-login",
                remote_os_user: "hpc_alice",
                credential_mode: SshCredentialMode::SshAgent,
                credential_ref: "agent://bob",
                quota_max_sessions: 2,
                expires_at: None,
            },
        ),
        Err(SshIdentityError::AccessDenied(_))
    ));

    // 4. Host-key mismatch must fail closed without silent TOFU
    let mismatch = open_ssh_session(
        conn,
        &OpenSshSessionInput {
            caller_os_actor: "os_alice",
            selected_username: Some("alice"),
            project_name_or_id: Some(&proj.project_id),
            profile_name: "hpc-login",
            presented_host_key_sha256: "SHA256:ROGUEHOSTKEY000000000000000000",
            remote_workdir: "/scratch/alice",
            session_expires_at: Some("2099-01-01T00:00:00Z"),
        },
    )
    .unwrap_err();
    assert!(matches!(mismatch, SshIdentityError::HostKeyMismatch { .. }));

    // Caller impersonating `alice` from `os_bob` must fail closed
    let imp = open_ssh_session(
        conn,
        &OpenSshSessionInput {
            caller_os_actor: "os_bob",
            selected_username: Some("alice"),
            project_name_or_id: None,
            profile_name: "hpc-login",
            presented_host_key_sha256: fp,
            remote_workdir: "/scratch/alice",
            session_expires_at: None,
        },
    )
    .unwrap_err();
    assert!(matches!(imp, SshIdentityError::AccessDenied(_)));

    // 5. Open valid session, attach/detach/terminate, and verify protocol vs OpenPBS separation
    let sess = open_ssh_session(
        conn,
        &OpenSshSessionInput {
            caller_os_actor: "os_alice",
            selected_username: Some("alice"),
            project_name_or_id: Some(&proj.project_id),
            profile_name: "hpc-login",
            presented_host_key_sha256: fp,
            remote_workdir: "/scratch/alice/rtl-cluster",
            session_expires_at: Some("2099-01-01T00:00:00Z"),
        },
    )
    .unwrap();
    assert_eq!(sess.remote_protocol_version, REMOTE_SSH_PROTOCOL_VERSION);
    assert_eq!(sess.connectivity_mode, SSH_CONNECTIVITY_MODE);
    assert_eq!(sess.project_id.as_deref(), Some(proj.project_id.as_str()));

    let att = transition_ssh_session(conn, "os_alice", &sess.session_id, "attached").unwrap();
    assert_eq!(att.state, "attached");
    let det = transition_ssh_session(conn, "os_alice", &sess.session_id, "detached").unwrap();
    assert_eq!(det.state, "detached");
    let term = transition_ssh_session(conn, "os_alice", &sess.session_id, "terminated").unwrap();
    assert_eq!(term.state, "terminated");

    // 6. Expired session cleanup
    let exp_sess = open_ssh_session(
        conn,
        &OpenSshSessionInput {
            caller_os_actor: "os_alice",
            selected_username: Some("alice"),
            project_name_or_id: Some(&proj.project_id),
            profile_name: "hpc-login",
            presented_host_key_sha256: fp,
            remote_workdir: "/scratch/alice",
            session_expires_at: Some("2000-01-01T00:00:00Z"),
        },
    )
    .unwrap();
    assert!(!exp_sess.session_id.is_empty());
    let cleaned = cleanup_expired_ssh_sessions(conn).unwrap();
    assert_eq!(cleaned, 1);

    // 7. Revoked identity blocks new sessions; audit records identify immutable cuprum_user_id + project
    revoke_cuprum_identity(conn, "alice").unwrap();
    let rev_err = open_ssh_session(
        conn,
        &OpenSshSessionInput {
            caller_os_actor: "os_alice",
            selected_username: Some("alice"),
            project_name_or_id: None,
            profile_name: "hpc-login",
            presented_host_key_sha256: fp,
            remote_workdir: "/scratch/alice",
            session_expires_at: None,
        },
    )
    .unwrap_err();
    assert!(matches!(rev_err, SshIdentityError::AccessDenied(_)));

    let audits = list_ssh_audit_events(conn, Some(&id_alice.cuprum_user_id), 20).unwrap();
    assert!(audits.len() >= 4);
    assert!(audits
        .iter()
        .all(|a| a.cuprum_user_id == id_alice.cuprum_user_id));

    let _ = fs::remove_dir_all(&tmp);
}
