use cuprum_core::{
    associate_project_tool, create_project_for_actor, open_project_for_actor, ConflictOutcome,
    CuprumEngine, FactKind, GraphContextBackend, GraphContextError, GraphEntityKind,
    SqliteGraphContextStore, UpsertGraphEdgeInput, UpsertGraphNodeInput, WorkspaceLayoutConfig,
    CURRENT_SCHEMA_VERSION,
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
fn m2_graph_context_isolation_provenance_conflict_tombstone_backup_and_benchmark() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m2_ctx_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let reg_path = repo_registry_path();
    let reg_db = tmp.join("cuprum.sqlite");
    let layout = WorkspaceLayoutConfig::from_root(&tmp);

    let mut engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
        .expect("open engine with v15 migrations");
    engine.layout = layout.clone();
    assert_eq!(
        engine.migration_report.current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert!(engine.migration_report.applied_versions.contains(&15));

    let conn = &engine.state_conn;
    let proj_a =
        create_project_for_actor(conn, &layout, "alice", "alpha-rtl", "Alpha", None, None).unwrap();
    let proj_b =
        create_project_for_actor(conn, &layout, "bob", "beta-pcb", "Beta", None, None).unwrap();
    fs::write(
        PathBuf::from(&proj_a.root_path).join("top.v"),
        "module top; endmodule\n",
    )
    .unwrap();
    associate_project_tool(conn, &proj_a.project_id, "iverilog").unwrap();
    open_project_for_actor(conn, "alice", &proj_a.project_id).unwrap();

    let store = SqliteGraphContextStore::new(conn);

    // 1. All 21 entity kinds parse/roundtrip cleanly
    assert_eq!(GraphEntityKind::all().len(), 21);
    for &kind in GraphEntityKind::all() {
        assert_eq!(GraphEntityKind::parse(kind.as_str()).unwrap(), kind);
    }

    // 2. Incremental reconciliation populates Project, Host, User, Role, Tool, Dependency, Repository, File
    let rep = store
        .reconcile_project("alice", Some(&proj_a.project_id), &engine.registry, &layout)
        .unwrap();
    assert!(rep.nodes_upserted >= 6);
    assert!(rep.edges_upserted >= 5);

    // 3. Provenance ranking & conflict resolution: Observed beats Inferred; Inferred cannot overwrite Observed
    let (obs_node, out1) = store
        .upsert_node(
            "alice",
            &proj_a.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Build,
                external_key: "build-001",
                label: "Observed RTL Build Authorization: Bearer s3cr3t",
                fact_kind: FactKind::Observed,
                provenance_source: "podman:exec",
                provenance_record_id: "exec-001",
                confidence: 0.95,
                properties: serde_json::json!({ "api_token": "leak-me-not", "exit_code": 0 }),
                expires_at: None,
            },
        )
        .unwrap();
    assert_eq!(out1, ConflictOutcome::Inserted);
    assert!(!obs_node.label.contains("s3cr3t"));
    assert_eq!(obs_node.properties["api_token"], "[REDACTED]");

    let (_, out2) = store
        .upsert_node(
            "alice",
            &proj_a.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Build,
                external_key: "build-001",
                label: "Stale Inferred Override",
                fact_kind: FactKind::Inferred,
                provenance_source: "heuristic",
                provenance_record_id: "h-1",
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: None,
            },
        )
        .unwrap();
    assert_eq!(out2, ConflictOutcome::PreservedHigherRank);

    // 4. Stale node expiry & pruning
    let (stale_node, _) = store
        .upsert_node(
            "alice",
            &proj_a.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Task,
                external_key: "stale-task",
                label: "Expired Task",
                fact_kind: FactKind::Declared,
                provenance_source: "test",
                provenance_record_id: "t-stale",
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: Some("2000-01-01T00:00:00Z"),
            },
        )
        .unwrap();
    let queried_live = store
        .query_nodes(
            "alice",
            Some(&proj_a.project_id),
            None,
            Some("stale-task"),
            false,
            10,
        )
        .unwrap();
    assert!(
        queried_live.is_empty(),
        "expired nodes must be excluded by default"
    );
    let purged = store
        .purge_expired_and_tombstoned("alice", &proj_a.project_id)
        .unwrap();
    assert!(purged >= 1);
    let _ = stale_node;

    // 5. Cross-project ACL isolation: Alice cannot access Bob's project B; Project B cannot link Project A node
    let (b_node, _) = store
        .upsert_node(
            "bob",
            &proj_b.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Module,
                external_key: "secret-rf",
                label: "Bob Secret RF",
                fact_kind: FactKind::Observed,
                provenance_source: "local",
                provenance_record_id: "m1",
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: None,
            },
        )
        .unwrap();

    let alice_reads_b = store.query_nodes("alice", Some(&proj_b.project_id), None, None, false, 50);
    assert!(matches!(
        alice_reads_b,
        Err(GraphContextError::AccessDenied(_, _))
    ));

    let cross_edge = store.upsert_edge(
        "bob",
        &proj_b.project_id,
        &UpsertGraphEdgeInput {
            from_node_id: &b_node.node_id,
            to_node_id: &obs_node.node_id,
            rel_type: "steal_ref",
            edge_version: 1,
            fact_kind: FactKind::Declared,
            provenance_source: "attacker",
            provenance_record_id: "x1",
            confidence: 1.0,
            properties: serde_json::json!({}),
            expires_at: None,
        },
    );
    assert!(matches!(
        cross_edge,
        Err(GraphContextError::AccessDenied(_, _))
    ));

    // 6. Export/import SHA-256 verification and tamper rejection
    let mut bundle = store
        .export_project_bundle("alice", Some(&proj_a.project_id))
        .unwrap();
    assert!(!bundle.nodes.is_empty());
    let imported = store
        .import_project_bundle("alice", Some(&proj_a.project_id), &bundle)
        .unwrap();
    assert!(imported >= bundle.nodes.len() as u64);

    bundle.sha256 = "0".repeat(64);
    let tamper_err = store.import_project_bundle("alice", Some(&proj_a.project_id), &bundle);
    assert!(matches!(
        tamper_err,
        Err(GraphContextError::IntegrityFailed(_))
    ));

    // 7. Benchmark: 200 nodes + chain traversal completes well under threshold without corrupting relational state
    let mut prev_id = obs_node.node_id.clone();
    for idx in 0..200 {
        let key = format!("bench-art-{idx}");
        let (n, _) = store
            .upsert_node(
                "alice",
                &proj_a.project_id,
                &UpsertGraphNodeInput {
                    entity_kind: GraphEntityKind::Artifact,
                    external_key: &key,
                    label: &key,
                    fact_kind: FactKind::Observed,
                    provenance_source: "bench",
                    provenance_record_id: &key,
                    confidence: 1.0,
                    properties: serde_json::json!({}),
                    expires_at: None,
                },
            )
            .unwrap();
        if idx < 8 {
            store
                .upsert_edge(
                    "alice",
                    &proj_a.project_id,
                    &UpsertGraphEdgeInput {
                        from_node_id: &prev_id,
                        to_node_id: &n.node_id,
                        rel_type: "produced",
                        edge_version: 1,
                        fact_kind: FactKind::Observed,
                        provenance_source: "bench",
                        provenance_record_id: &key,
                        confidence: 1.0,
                        properties: serde_json::json!({}),
                        expires_at: None,
                    },
                )
                .unwrap();
            prev_id = n.node_id;
        }
    }
    let trav = store
        .traverse(
            "alice",
            Some(&proj_a.project_id),
            &obs_node.node_id,
            6,
            None,
        )
        .unwrap();
    assert_eq!(trav.project_id, proj_a.project_id);
    assert!(trav.nodes.len() >= 5);
    assert!(trav.duration_ms < 5000);

    // Tombstone & verify relational `projects` table remains intact
    store
        .tombstone_node("alice", &proj_a.project_id, &obs_node.node_id)
        .unwrap();
    let p_check = engine
        .get_project_for_actor("alice", &proj_a.project_id)
        .unwrap();
    assert!(p_check.is_some());

    let _ = fs::remove_dir_all(&tmp);
}
