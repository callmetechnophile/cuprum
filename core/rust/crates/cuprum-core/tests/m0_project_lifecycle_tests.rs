use cuprum_core::{
    create_project_for_actor, delete_project_staged, get_active_project_for_actor,
    get_project_for_actor, grant_project_membership, list_projects_for_actor,
    open_project_for_actor, register_project_resource, CuprumEngine, ProjectError,
    ProjectLifecycleState, ProjectRole, WorkspaceLayoutConfig, CURRENT_SCHEMA_VERSION,
};
use rusqlite::params;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use storage_manager::StorageUsage;

fn repo_registry_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join("registry/data/electronics-tools.json")
}

#[test]
fn m0_project_lifecycle_isolation_staged_delete_and_global_scope() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m0_life_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let reg_path = repo_registry_path();
    let reg_db = tmp.join("cuprum.sqlite");
    let layout = WorkspaceLayoutConfig::from_root(&tmp);

    let mut engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
        .expect("open engine with v13 migrations");
    engine.layout = layout.clone();
    assert_eq!(
        engine.migration_report.current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert!(engine.migration_report.applied_versions.contains(&13));

    // Non-project default scope is `global`
    assert!(engine.active_project_for_actor("alice").unwrap().is_none());

    // Reject invalid / reserved / traversal project names and secret descriptions
    for bad in [
        "",
        "global",
        "default",
        "../escape",
        "bad/name",
        "-leading",
        "a b",
    ] {
        assert!(
            matches!(
                engine.create_project_for_actor("alice", bad, "desc", None, None),
                Err(cuprum_core::CoreError::Project(ProjectError::InvalidName(
                    ..
                )))
            ),
            "expected invalid name error for `{bad}`"
        );
    }
    assert!(matches!(
        engine.create_project_for_actor(
            "alice",
            "ok-proj",
            "api_key=ya29.secret_value",
            None,
            None
        ),
        Err(cuprum_core::CoreError::Project(
            ProjectError::SecretPayloadForbidden
        ))
    ));

    // Create two projects for alice and one for bob (idempotent create + collision detection)
    let p1 = engine
        .create_project_for_actor(
            "alice",
            "eda-pll-v1",
            "PLL design",
            Some("ngspice"),
            Some("idem-1"),
        )
        .unwrap();
    assert_eq!(p1.owner_user_id, "alice");
    assert_eq!(p1.lifecycle_state, ProjectLifecycleState::Active);
    assert!(p1.root_path.join("inputs").exists());
    assert!(p1.root_path.join("outputs").exists());
    assert!(p1.root_path.join("metadata").exists());
    assert!(p1.root_path.join("logs").exists());

    // Same idempotency key returns identical project ID
    let p1_replay = engine
        .create_project_for_actor(
            "alice",
            "eda-pll-v1",
            "PLL design",
            Some("ngspice"),
            Some("idem-1"),
        )
        .unwrap();
    assert_eq!(p1_replay.project_id, p1.project_id);

    // Collision by name without matching idempotency key is rejected
    assert!(matches!(
        engine.create_project_for_actor("bob", "eda-pll-v1", "collision", None, None),
        Err(cuprum_core::CoreError::Project(
            ProjectError::AlreadyExists(_)
        ))
    ));

    let p2 = engine
        .create_project_for_actor(
            "alice",
            "rtl-core-v2",
            "RISC-V RTL",
            Some("verilator"),
            None,
        )
        .unwrap();
    let p_bob = engine
        .create_project_for_actor("bob", "bob-sensor", "Sensor board", None, None)
        .unwrap();

    // Isolated file payload inside p1 must not appear in p2 or p_bob
    fs::write(p1.root_path.join("inputs/secret_netlist.sp"), "* netlist").unwrap();
    assert!(!p2.root_path.join("inputs/secret_netlist.sp").exists());

    // Cross-user isolation: bob cannot list or open alice's projects; alice cannot open bob's
    assert_eq!(engine.list_projects_for_actor("bob").unwrap().len(), 1);
    assert!(matches!(
        engine.open_project_for_actor("bob", "eda-pll-v1"),
        Err(cuprum_core::CoreError::Project(ProjectError::Unauthorized(
            ..
        )))
    ));

    // Grant viewer membership to bob -> bob can inspect/open, still cannot delete
    grant_project_membership(
        &engine.state_conn,
        "alice",
        "eda-pll-v1",
        "bob",
        ProjectRole::Viewer,
    )
    .unwrap();
    let opened_bob = open_project_for_actor(&engine.state_conn, "bob", "eda-pll-v1").unwrap();
    assert_eq!(opened_bob.caller_role, Some(ProjectRole::Viewer));
    assert!(opened_bob.active);

    // Alice opens p2 -> becomes active context for alice without affecting bob
    let opened_alice = engine
        .open_project_for_actor("alice", "rtl-core-v2")
        .unwrap();
    assert_eq!(opened_alice.project_id, p2.project_id);
    assert_eq!(
        engine
            .active_project_for_actor("alice")
            .unwrap()
            .unwrap()
            .project_id,
        p2.project_id
    );
    assert_eq!(
        get_active_project_for_actor(&engine.state_conn, "bob")
            .unwrap()
            .unwrap()
            .project_id,
        p1.project_id
    );

    // Staged deletion: unconfirmed rejected; unauthorized viewer rejected
    assert!(matches!(
        engine.delete_project_staged("alice", "eda-pll-v1", false),
        Err(cuprum_core::CoreError::Project(
            ProjectError::DeletionRequiresConfirmation(_)
        ))
    ));
    assert!(matches!(
        delete_project_staged(&engine.state_conn, &layout, "bob", "eda-pll-v1", true),
        Err(ProjectError::Unauthorized(..))
    ));

    // Active local dependency + remote resource: blocked safely without losing local dir or remote ref
    register_project_resource(
        &engine.state_conn,
        &p1.project_id,
        "job-running-1",
        "active_job",
        "active",
        false,
        "verilator sim running",
    )
    .unwrap();
    register_project_resource(
        &engine.state_conn,
        &p1.project_id,
        "drive-folder-1",
        "google_drive_folder",
        "linked",
        true,
        "CUPRUM/eda-pll-v1",
    )
    .unwrap();
    assert!(matches!(
        engine.delete_project_staged("alice", "eda-pll-v1", true),
        Err(cuprum_core::CoreError::Project(
            ProjectError::DeletionBlocked(..)
        ))
    ));
    assert!(p1.root_path.exists());
    assert_eq!(
        get_project_for_actor(&engine.state_conn, "alice", "eda-pll-v1")
            .unwrap()
            .unwrap()
            .lifecycle_state,
        ProjectLifecycleState::Active
    );

    // Release active job AND simulate interrupted prior deletion stuck in `deleting_pending`
    engine
        .state_conn
        .execute(
            "UPDATE project_resources SET state = 'completed' WHERE resource_id = 'job-running-1'",
            [],
        )
        .unwrap();
    engine
        .state_conn
        .execute(
            "UPDATE projects SET lifecycle_state = 'deleting_pending' WHERE project_id = ?1",
            params![p1.project_id],
        )
        .unwrap();

    // Confirmed delete resumes from `deleting_pending`, removes local dir, preserves remote ref, tombstones metadata
    let del = engine
        .delete_project_staged("alice", "eda-pll-v1", true)
        .unwrap();
    assert_eq!(del.lifecycle_state, ProjectLifecycleState::DeletedTombstone);
    assert!(del.local_dir_removed);
    assert_eq!(del.preserved_remote_resources, 1);
    assert!(!p1.root_path.exists());
    assert!(p_bob.root_path.exists());

    // Cannot reopen tombstoned project, and list omits tombstoned projects
    assert!(matches!(
        engine.open_project_for_actor("alice", "eda-pll-v1"),
        Err(cuprum_core::CoreError::Project(
            ProjectError::InvalidLifecycleState(..)
        ))
    ));
    assert!(list_projects_for_actor(&engine.state_conn, "alice")
        .unwrap()
        .iter()
        .all(|p| p.project_id != p1.project_id));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m0_concurrent_project_creation_race_allows_exactly_one_winner() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m0_race_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("cuprum_state.sqlite");
    let reg_db = tmp.join("cuprum.sqlite");
    let reg_path = repo_registry_path();
    let layout = WorkspaceLayoutConfig::from_root(&tmp);

    // Initialize migrated state DB once
    {
        let _eng = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default()).unwrap();
    }

    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for idx in 0..2 {
        let b = Arc::clone(&barrier);
        let db = db_path.clone();
        let lay = layout.clone();
        handles.push(std::thread::spawn(move || {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.busy_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            b.wait();
            create_project_for_actor(
                &conn,
                &lay,
                &format!("user{idx}"),
                "shared-race-proj",
                "race test",
                None,
                None,
            )
        }));
    }

    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let ok_count = results.iter().filter(|r| r.is_ok()).count();
    let collision_count = results.iter().filter(|r| r.is_err()).count();
    assert_eq!(ok_count, 1);
    assert_eq!(collision_count, 1);

    let _ = fs::remove_dir_all(&tmp);
}
