use chrono::{Duration, Utc};
use container_manager::LocalImageInfo;
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::PathBuf;
use tool_library::{
    build_startup_update_report, defer_tool_update, ensure_library_schema, execute_update_all,
    get_installed_tool, ignore_tool_version, inspect_tool_status, install_tool_on_demand,
    install_tool_with_options, list_update_history, resolve_tool_dependencies_for_arch,
    select_release_asset_for_arch, upsert_installed_tool, CatalogToolRecord, DependencyError,
    HostTargetSpec, InstallAction, InstallationError, InstalledToolRow, ProvisionResult,
    ReleaseAssetMetadata, ToolCatalog, ToolProvisioner,
};
use version_discovery_engine::{
    record_discovery_run, save_check_outcome, DiscoveryRunRecord, ReleaseCheckOutcome,
    ReleaseCheckStatus,
};

fn repo_root() -> PathBuf {
    // core/rust/crates/tool-library -> ../../../../
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

struct MockProvisioner {
    local_images: Vec<LocalImageInfo>,
    fail_tools: HashSet<String>,
    builds_invoked: Vec<String>,
}

impl MockProvisioner {
    fn new(local_images: Vec<LocalImageInfo>) -> Self {
        Self {
            local_images,
            fail_tools: HashSet::new(),
            builds_invoked: Vec::new(),
        }
    }
}

impl ToolProvisioner for MockProvisioner {
    fn list_local_images(&mut self) -> Vec<LocalImageInfo> {
        self.local_images.clone()
    }

    fn build_and_verify_tool(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
    ) -> Result<ProvisionResult, InstallationError> {
        self.builds_invoked.push(tool.id.clone());
        if self.fail_tools.contains(&tool.id) {
            return Err(InstallationError::VerificationFailed {
                tool_id: tool.id.clone(),
                message: "simulated build failure".to_string(),
            });
        }
        let img_name = format!(
            "{}:{}",
            tool.installation
                .container_image
                .as_deref()
                .unwrap_or("localhost/cuprum-fpga"),
            tool.installation
                .container_tag
                .as_deref()
                .unwrap_or("latest")
        );
        let ver = target_version.unwrap_or("1.0.0").to_string();
        let digest = format!("sha256:new-{ver}");
        Ok(ProvisionResult {
            installed_version: Some(ver),
            container_image: img_name,
            image_digest: digest,
            image_id: None,
            manifest_digest: None,
            image_architecture: None,
            verification_passed: true,
            verified_version_output: None,
            verification_axes: None,
            notes: "mock built".to_string(),
        })
    }
}

fn seed_installed(conn: &Connection, id: &str, version: &str, image: &str, digest: &str) {
    upsert_installed_tool(
        conn,
        &InstalledToolRow {
            tool_id: id.into(),
            installed_version: Some(version.into()),
            approved_version: Some(version.into()),
            container_image: image.into(),
            image_digest: Some(digest.into()),
            dependencies: Vec::new(),
            installation_source: Some("apt".into()),
            install_state: "installed".into(),
            update_state: "up_to_date".into(),
            project_associations: Vec::new(),
            installed_edition: None,
            verified_at: Some("2026-12-01T00:00:00Z".into()),
            host_architecture: None,
            execution_architecture: None,
            target_architecture: None,
            package_architecture: None,
            image_architecture: None,
            build_target_triple: None,
            host_distro_id: None,
            host_distro_family: None,
            host_libc: None,
            host_support_tier: None,
            container_base_distro: None,
            ..Default::default()
        },
    )
    .unwrap();
}

#[test]
fn catalog_has_137_unique_tools_multi_category_mapping_and_excludes_external() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    assert_eq!(catalog.list_tools().len(), 137);
    assert_eq!(catalog.list_categories().len(), 11);

    let verilator = catalog.get_tool("verilator").unwrap();
    assert!(verilator.categories.contains(&"ic_design".to_string()));
    assert!(verilator.categories.contains(&"fpga_rtl".to_string()));

    assert!(catalog.get_tool("ansys").is_err());
    assert!(catalog.get_tool("comsol").is_err());
    assert!(catalog.get_tool("vscode_server").is_err());
}

#[test]
fn on_demand_install_reuses_matching_image_and_digest_without_building() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    seed_installed(
        &conn,
        "yosys",
        "0.52",
        "localhost/cuprum-fpga:latest",
        "sha256:fpga1",
    );

    let mut prov = MockProvisioner::new(vec![LocalImageInfo {
        image_name: "localhost/cuprum-fpga:latest".into(),
        digest: Some("sha256:fpga1".into()),
        size_bytes: Some(1024),
        architecture: Some(HostTargetSpec::default().architecture),
        os: Some("linux".into()),
        ..Default::default()
    }]);
    let host = HostTargetSpec::default();

    let status =
        inspect_tool_status(&conn, &catalog, None, &prov.local_images, &host, "yosys").unwrap();
    assert_eq!(status.action, InstallAction::ReusedExisting);
    assert!(status.verification_passed);

    let after = install_tool_on_demand(
        &conn,
        &catalog,
        None,
        &mut prov,
        &host,
        "yosys",
        None,
        true,
        Some("demo-proj"),
    )
    .unwrap();
    assert_eq!(after.action, InstallAction::ReusedExisting);
    assert!(prov.builds_invoked.is_empty());

    let stored = get_installed_tool(&conn, "yosys").unwrap().unwrap();
    assert!(stored
        .project_associations
        .contains(&"demo-proj".to_string()));
}

#[test]
fn startup_notifications_cover_all_states_and_user_defer_ignore_choices() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    let host = HostTargetSpec::default();
    let now = Utc::now();

    // 1. Never checked
    let rep_never = build_startup_update_report(&conn, &catalog, &host, now).unwrap();
    assert!(rep_never.never_checked);
    assert!(rep_never.summary_line.contains("Initial version discovery"));
    assert!(rep_never.no_tools_modified);

    // Record a clean discovery run & installed tools
    record_discovery_run(
        &conn,
        &DiscoveryRunRecord {
            run_id: "r1".into(),
            started_at: now.to_rfc3339(),
            completed_at: Some(now.to_rfc3339()),
            trigger: "timer".into(),
            tools_checked: 3,
            updates_found: 0,
            failures: 0,
            status: "completed".into(),
            details_json: "{}".into(),
        },
    )
    .unwrap();
    seed_installed(
        &conn,
        "yosys",
        "0.52",
        "localhost/cuprum-fpga:latest",
        "sha256:1",
    );
    seed_installed(
        &conn,
        "verilator",
        "5.034",
        "localhost/cuprum-fpga:latest",
        "sha256:1",
    );
    seed_installed(
        &conn,
        "ngspice",
        "43",
        "localhost/cuprum-icdesign:latest",
        "sha256:2",
    );

    // Seed up-to-date states -> all up to date
    for (id, ver) in [("yosys", "0.52"), ("verilator", "5.034"), ("ngspice", "43")] {
        save_check_outcome(
            &conn,
            &ReleaseCheckOutcome {
                tool_id: id.into(),
                status: ReleaseCheckStatus::NoNewVersion,
                installed_version: Some(ver.into()),
                latest_available_version: Some(ver.into()),
                last_verified_upstream_version: Some(ver.into()),
                release_url: None,
                release_date: None,
                checksum_sha256: None,
                etag: None,
                last_modified: None,
                update_available: false,
                installation_changed: false,
                checked_at: now.to_rfc3339(),
                last_successful_check_at: Some(now.to_rfc3339()),
                message: None,
            },
        )
        .unwrap();
    }

    let rep_ok = build_startup_update_report(&conn, &catalog, &host, now).unwrap();
    assert_eq!(rep_ok.updates_available, 0);
    assert_eq!(rep_ok.up_to_date, 3);
    assert_eq!(
        rep_ok.summary_line,
        "Cuprum: All installed tools are up to date."
    );

    // Newer versions discovered + incompatible arm64 host test + unknown source for ngspice
    save_check_outcome(
        &conn,
        &ReleaseCheckOutcome {
            tool_id: "yosys".into(),
            status: ReleaseCheckStatus::NewVersionFound,
            installed_version: Some("0.52".into()),
            latest_available_version: Some("0.53".into()),
            last_verified_upstream_version: Some("0.53".into()),
            release_url: None,
            release_date: None,
            checksum_sha256: None,
            etag: None,
            last_modified: None,
            update_available: true,
            installation_changed: false,
            checked_at: now.to_rfc3339(),
            last_successful_check_at: Some(now.to_rfc3339()),
            message: None,
        },
    )
    .unwrap();
    save_check_outcome(
        &conn,
        &ReleaseCheckOutcome {
            tool_id: "verilator".into(),
            status: ReleaseCheckStatus::NewVersionFound,
            installed_version: Some("5.034".into()),
            latest_available_version: Some("5.036".into()),
            last_verified_upstream_version: Some("5.036".into()),
            release_url: None,
            release_date: None,
            checksum_sha256: None,
            etag: None,
            last_modified: None,
            update_available: true,
            installation_changed: false,
            checked_at: now.to_rfc3339(),
            last_successful_check_at: Some(now.to_rfc3339()),
            message: None,
        },
    )
    .unwrap();
    save_check_outcome(
        &conn,
        &ReleaseCheckOutcome {
            tool_id: "ngspice".into(),
            status: ReleaseCheckStatus::SourceUnavailable,
            installed_version: Some("43".into()),
            latest_available_version: None,
            last_verified_upstream_version: None,
            release_url: None,
            release_date: None,
            checksum_sha256: None,
            etag: None,
            last_modified: None,
            update_available: false,
            installation_changed: false,
            checked_at: now.to_rfc3339(),
            last_successful_check_at: None,
            message: Some("timeout".into()),
        },
    )
    .unwrap();

    let rep_upd = build_startup_update_report(&conn, &catalog, &host, now).unwrap();
    assert_eq!(rep_upd.updates_available, 2);
    assert_eq!(rep_upd.unknown_status, 1);
    assert!(rep_upd.formatted_report.contains("CUPRUM UPDATE REPORT"));
    assert!(rep_upd
        .formatted_report
        .contains("No tools have been modified."));

    // Host mismatch flags incompatible update (e.g. Debian armhf host when tools target amd64/arm64)
    let arm_host = HostTargetSpec::new("debian-13-trixie", "armhf");
    let rep_incompat = build_startup_update_report(&conn, &catalog, &arm_host, now).unwrap();
    assert!(rep_incompat.incompatible_updates >= 1);

    // Pretty Debian 13 OS-release name normalizes cleanly to debian-13-trixie
    let pretty_host = HostTargetSpec::new("Debian GNU/Linux 13 (trixie)", "amd64");
    let compat = tool_library::assess_tool_compatibility(
        catalog.get_tool("yosys").unwrap(),
        &pretty_host,
        Some("0.52"),
        Some("0.53"),
    );
    assert!(compat.compatible);

    // Defer yosys & ignore verilator
    defer_tool_update(&conn, "yosys", &(now + Duration::days(3)).to_rfc3339()).unwrap();
    ignore_tool_version(&conn, "verilator", "5.036").unwrap();
    let rep_muted = build_startup_update_report(&conn, &catalog, &host, now).unwrap();
    assert_eq!(rep_muted.updates_available, 0);
}

#[test]
fn update_all_requires_confirmation_and_preserves_prior_on_partial_failure() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    let host = HostTargetSpec::default();
    let now = Utc::now().to_rfc3339();

    seed_installed(
        &conn,
        "yosys",
        "0.52",
        "localhost/cuprum-fpga:latest",
        "sha256:y52",
    );
    seed_installed(
        &conn,
        "verilator",
        "5.034",
        "localhost/cuprum-fpga:latest",
        "sha256:v5034",
    );

    for (id, inst, avail) in [("yosys", "0.52", "0.53"), ("verilator", "5.034", "5.036")] {
        save_check_outcome(
            &conn,
            &ReleaseCheckOutcome {
                tool_id: id.into(),
                status: ReleaseCheckStatus::NewVersionFound,
                installed_version: Some(inst.into()),
                latest_available_version: Some(avail.into()),
                last_verified_upstream_version: Some(avail.into()),
                release_url: None,
                release_date: None,
                checksum_sha256: None,
                etag: None,
                last_modified: None,
                update_available: true,
                installation_changed: false,
                checked_at: now.clone(),
                last_successful_check_at: Some(now.clone()),
                message: None,
            },
        )
        .unwrap();
    }

    let mut prov = MockProvisioner::new(vec![]);
    prov.fail_tools.insert("verilator".into());

    // Unconfirmed: must NOT execute or build anything!
    let preview =
        execute_update_all(&conn, &catalog, None, &mut prov, &host, &[], None, false).unwrap();
    assert!(!preview.executed);
    assert_eq!(preview.plan.total_eligible, 2);
    assert!(prov.builds_invoked.is_empty());

    // Confirmed: yosys succeeds -> 0.53; verilator fails -> prior 5.034 & digest preserved!
    let exec_rep =
        execute_update_all(&conn, &catalog, None, &mut prov, &host, &[], None, true).unwrap();
    assert!(exec_rep.executed);
    assert_eq!(exec_rep.succeeded_count, 1);
    assert_eq!(exec_rep.failed_count, 1);

    let yosys_row = get_installed_tool(&conn, "yosys").unwrap().unwrap();
    assert_eq!(yosys_row.installed_version.as_deref(), Some("0.53"));

    let verilator_row = get_installed_tool(&conn, "verilator").unwrap().unwrap();
    assert_eq!(verilator_row.installed_version.as_deref(), Some("5.034"));
    assert_eq!(verilator_row.image_digest.as_deref(), Some("sha256:v5034"));

    let hist = list_update_history(&conn, 10).unwrap();
    assert_eq!(hist.len(), 2);
}

#[test]
fn ovito_editions_require_selection_enforce_pro_license_and_preserve_on_upgrade() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    let host = HostTargetSpec::default();
    let mut prov = MockProvisioner::new(vec![]);

    let ovito = catalog.get_tool("ovito").unwrap();
    assert!(ovito
        .editions
        .iter()
        .any(|e| e.id == "basic" && e.is_default && !e.requires_license));
    assert!(ovito
        .editions
        .iter()
        .any(|e| e.id == "pro" && e.requires_license));
    assert!(!ovito
        .installation
        .install_command
        .as_deref()
        .unwrap_or("")
        .contains("pip install"));

    // Confirmed install without selecting edition must prompt / require edition choice
    let err_sel = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &host,
        "ovito",
        Some("3.18.0"),
        true,
        None,
        None,
        false,
    )
    .unwrap_err();
    assert!(matches!(
        err_sel,
        InstallationError::EditionSelectionRequired { .. }
    ));

    // Selecting Pro without license must block & surface official OVITO sales/FAQ links
    let err_lic = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &host,
        "ovito",
        Some("3.18.0"),
        true,
        None,
        Some("pro"),
        false,
    )
    .unwrap_err();
    match err_lic {
        InstallationError::LicenseRequired {
            sales_url, faq_url, ..
        } => {
            assert_eq!(sales_url.as_deref(), Some("https://www.ovito.org/sales/"));
            assert_eq!(faq_url.as_deref(), Some("https://www.ovito.org/faqs/"));
        }
        other => panic!("Expected LicenseRequired, got {other:?}"),
    }

    // Installing OVITO Pro with valid license records installed_edition = "pro"
    let installed_pro = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &host,
        "ovito",
        Some("3.17.2"),
        true,
        None,
        Some("pro"),
        true,
    )
    .unwrap();
    assert_eq!(installed_pro.installed_edition.as_deref(), Some("pro"));

    // Simulate upstream update discovery -> batch update preserves Pro edition & license activation!
    let now = Utc::now().to_rfc3339();
    save_check_outcome(
        &conn,
        &ReleaseCheckOutcome {
            tool_id: "ovito".into(),
            status: ReleaseCheckStatus::NewVersionFound,
            installed_version: Some("3.17.2".into()),
            latest_available_version: Some("3.18.0".into()),
            last_verified_upstream_version: Some("3.18.0".into()),
            release_url: Some("https://conda.ovito.org".into()),
            release_date: None,
            checksum_sha256: None,
            etag: None,
            last_modified: None,
            update_available: true,
            installation_changed: false,
            checked_at: now.clone(),
            last_successful_check_at: Some(now),
            message: None,
        },
    )
    .unwrap();

    let upd = execute_update_all(&conn, &catalog, None, &mut prov, &host, &[], None, true).unwrap();
    assert_eq!(upd.succeeded_count, 1);
    let after = get_installed_tool(&conn, "ovito").unwrap().unwrap();
    assert_eq!(after.installed_version.as_deref(), Some("3.18.0"));
    assert_eq!(after.installed_edition.as_deref(), Some("pro"));
}

#[test]
fn update_all_orders_dependencies_respects_defer_and_skips_proprietary_saleae() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    let host = HostTargetSpec::default();
    let now = Utc::now();

    // Seed openocd (depends on usbutils / libusb / gdb? Wait: cocotb depends on iverilog/python, verilator, yosys)
    // Use python -> numpy -> scipy dependency chain or clang -> lld, and deferred git, plus proprietary saleae_logic
    seed_installed(
        &conn,
        "numpy",
        "2.2.0",
        "localhost/cuprum-tcad:latest",
        "sha256:n1",
    );
    seed_installed(
        &conn,
        "python",
        "3.13.0",
        "localhost/cuprum-toolchain:latest",
        "sha256:p1",
    );
    seed_installed(
        &conn,
        "yosys",
        "0.52",
        "localhost/cuprum-fpga:latest",
        "sha256:y1",
    );
    seed_installed(
        &conn,
        "saleae_logic",
        "2.4.14",
        "localhost/cuprum-instrumentation:latest",
        "sha256:s1",
    );

    for (id, cur, newv) in [
        ("numpy", "2.2.0", "2.2.4"),
        ("python", "3.13.0", "3.13.5"),
        ("yosys", "0.52", "0.53"),
        ("saleae_logic", "2.4.14", "2.4.22"),
    ] {
        save_check_outcome(
            &conn,
            &ReleaseCheckOutcome {
                tool_id: id.into(),
                status: ReleaseCheckStatus::NewVersionFound,
                installed_version: Some(cur.into()),
                latest_available_version: Some(newv.into()),
                last_verified_upstream_version: Some(newv.into()),
                release_url: None,
                release_date: None,
                checksum_sha256: None,
                etag: None,
                last_modified: None,
                update_available: true,
                installation_changed: false,
                checked_at: now.to_rfc3339(),
                last_successful_check_at: Some(now.to_rfc3339()),
                message: None,
            },
        )
        .unwrap();
    }

    defer_tool_update(&conn, "yosys", &(now + Duration::days(7)).to_rfc3339()).unwrap();

    let mut prov = MockProvisioner::new(vec![]);
    let rep = execute_update_all(&conn, &catalog, None, &mut prov, &host, &[], None, true).unwrap();
    assert_eq!(rep.succeeded_count, 2);
    assert_eq!(
        prov.builds_invoked,
        vec!["python".to_string(), "numpy".to_string()]
    );
    assert!(rep
        .plan
        .excluded_or_ineligible
        .iter()
        .any(|c| c.tool_id == "yosys" && c.reasons.iter().any(|r| r.contains("deferred"))));
    assert!(rep.plan.excluded_or_ineligible.iter().any(
        |c| c.tool_id == "saleae_logic" && c.reasons.iter().any(|r| r.contains("Proprietary"))
    ));
}

#[test]
fn stage0_blocks_arm64_amd64_only_tools_allows_noarch_and_rejects_cross_arch_reuse() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    let arm_host = HostTargetSpec::new("debian-13-trixie", "arm64");

    // 1. amd64-only tool (`ovito`) is blocked fail-closed on arm64
    let mut prov = MockProvisioner::new(vec![]);
    let err = install_tool_on_demand(
        &conn, &catalog, None, &mut prov, &arm_host, "ovito", None, true, None,
    )
    .unwrap_err();
    assert!(matches!(err, InstallationError::Incompatible { .. }));

    // 2. Pure-data `noarch` PDK (`sky130_pdk`) passes architecture compatibility on arm64
    let pdk_status =
        inspect_tool_status(&conn, &catalog, None, &[], &arm_host, "sky130_pdk").unwrap();
    assert!(
        pdk_status.compatible,
        "noarch sky130_pdk should be compatible on arm64; reasons={:?}",
        pdk_status.compatibility_reasons
    );

    // 3. Matching local image digest from wrong architecture (`amd64` on `arm64` host) MUST NOT be reused
    seed_installed(
        &conn,
        "yosys",
        "0.52",
        "localhost/cuprum-fpga:latest",
        "sha256:fpga-cross",
    );
    let wrong_img = LocalImageInfo {
        image_name: "localhost/cuprum-fpga:latest".into(),
        digest: Some("sha256:fpga-cross".into()),
        size_bytes: Some(2048),
        architecture: Some("amd64".into()),
        os: Some("linux".into()),
        ..Default::default()
    };
    let inspect_wrong = inspect_tool_status(
        &conn,
        &catalog,
        None,
        std::slice::from_ref(&wrong_img),
        &arm_host,
        "yosys",
    )
    .unwrap();
    assert_eq!(inspect_wrong.action, InstallAction::InstallRequired);
    assert!(inspect_wrong
        .compatibility_reasons
        .iter()
        .any(|r| r.contains("Cannot reuse local image")));

    // 4. Verified native install persists v8 SQLite architecture columns
    let amd_host = HostTargetSpec::new("debian-13-trixie", "amd64");
    let mut prov_amd = MockProvisioner::new(vec![]);
    let installed = install_tool_on_demand(
        &conn,
        &catalog,
        None,
        &mut prov_amd,
        &amd_host,
        "python",
        Some("3.13.5"),
        true,
        None,
    )
    .unwrap();
    assert_eq!(installed.action, InstallAction::Installed);
    let row = get_installed_tool(&conn, "python").unwrap().unwrap();
    assert_eq!(row.target_architecture.as_deref(), Some("amd64"));
    assert_eq!(row.execution_architecture.as_deref(), Some("amd64"));
    assert_eq!(row.package_architecture.as_deref(), Some("amd64"));
    assert_eq!(row.image_architecture.as_deref(), Some("amd64"));
    assert_eq!(
        row.build_target_triple.as_deref(),
        Some("x86_64-unknown-linux-gnu")
    );
}

#[test]
fn stage0_release_asset_metadata_and_transitive_dependency_mismatch() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();

    // 1. Metadata-driven asset matching refuses mismatched metadata even if filename looks misleading
    let misleading_assets = vec![
        ReleaseAssetMetadata {
            filename: "tool-arm64.tar.gz".into(),
            download_url: "https://example.org/wrong.tar.gz".into(),
            os: Some("linux".into()),
            architecture: Some("amd64".into()),
            sha256: None,
        },
        ReleaseAssetMetadata {
            filename: "tool-linux-aarch64.tar.gz".into(),
            download_url: "https://example.org/right.tar.gz".into(),
            os: Some("linux".into()),
            architecture: Some("arm64".into()),
            sha256: None,
        },
    ];
    let picked = select_release_asset_for_arch(
        "yosys",
        &misleading_assets,
        &environment_engine::CanonicalArch::Arm64,
    )
    .unwrap();
    assert_eq!(picked.download_url, "https://example.org/right.tar.gz");

    let x86_only = vec![ReleaseAssetMetadata {
        filename: "tool-linux-amd64.tar.gz".into(),
        download_url: "https://example.org/amd64.tar.gz".into(),
        os: Some("linux".into()),
        architecture: Some("amd64".into()),
        sha256: None,
    }];
    assert!(select_release_asset_for_arch(
        "yosys",
        &x86_only,
        &environment_engine::CanonicalArch::Arm64,
    )
    .is_err());

    // 2. Transitive dependency validation blocks openroad_flow_scripts on arm64 (depends on openroad/yosys)
    let dep_err = resolve_tool_dependencies_for_arch(
        &catalog,
        None,
        &["openroad_flow_scripts".to_string()],
        Some(&environment_engine::CanonicalArch::Arm64),
        &std::collections::HashMap::new(),
    )
    .unwrap_err();
    assert!(matches!(
        dep_err,
        DependencyError::Resolver(
            resolver_engine::ResolverError::DependencyArchitectureMismatch { .. }
        )
    ));
}

#[test]
fn stage0_batch_update_skips_mismatched_arch_row_without_halting_eligible_tools() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    let now = Utc::now();
    let host = HostTargetSpec::new("debian-13-trixie", "amd64");

    // Seed compatible amd64 python and mismatched arm64 yosys row
    seed_installed(
        &conn,
        "python",
        "3.13.0",
        "localhost/cuprum-toolchain:latest",
        "sha256:py1",
    );
    upsert_installed_tool(
        &conn,
        &InstalledToolRow {
            tool_id: "yosys".into(),
            installed_version: Some("0.52".into()),
            approved_version: Some("0.52".into()),
            container_image: "localhost/cuprum-fpga:latest".into(),
            image_digest: Some("sha256:arm64old".into()),
            dependencies: Vec::new(),
            installation_source: Some("apt".into()),
            install_state: "installed".into(),
            update_state: "up_to_date".into(),
            project_associations: Vec::new(),
            verified_at: Some(now.to_rfc3339()),
            installed_edition: None,
            host_architecture: Some("arm64".into()),
            execution_architecture: Some("arm64".into()),
            target_architecture: Some("arm64".into()),
            package_architecture: Some("arm64".into()),
            image_architecture: Some("arm64".into()),
            build_target_triple: Some("aarch64-linux-gnu".into()),
            host_distro_id: Some("debian".into()),
            host_distro_family: Some("debian".into()),
            host_libc: Some("glibc".into()),
            host_support_tier: Some("tier1_tested".into()),
            container_base_distro: Some("debian".into()),
            ..Default::default()
        },
    )
    .unwrap();

    for (id, cur, newv) in [("python", "3.13.0", "3.13.5"), ("yosys", "0.52", "0.53")] {
        save_check_outcome(
            &conn,
            &ReleaseCheckOutcome {
                tool_id: id.into(),
                status: ReleaseCheckStatus::NewVersionFound,
                installed_version: Some(cur.into()),
                latest_available_version: Some(newv.into()),
                last_verified_upstream_version: Some(newv.into()),
                release_url: None,
                release_date: None,
                checksum_sha256: None,
                etag: None,
                last_modified: None,
                update_available: true,
                installation_changed: false,
                checked_at: now.to_rfc3339(),
                last_successful_check_at: Some(now.to_rfc3339()),
                message: None,
            },
        )
        .unwrap();
    }

    let mut prov = MockProvisioner::new(vec![]);
    let rep = execute_update_all(&conn, &catalog, None, &mut prov, &host, &[], None, true).unwrap();
    assert_eq!(rep.succeeded_count, 1);
    assert_eq!(prov.builds_invoked, vec!["python".to_string()]);
    assert!(rep.plan.excluded_or_ineligible.iter().any(|c| {
        c.tool_id == "yosys"
            && c.reasons
                .iter()
                .any(|r| r.contains("mismatches host execution architecture"))
    }));
}

#[test]
fn non_debian_hosts_and_musl_libc_constraints_follow_stage0_01_rules() {
    use tool_library::{
        assess_host_binary_libc_compatibility, assess_tool_compatibility,
        CatalogPlatformRequirements,
    };
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let yosys = catalog.get_tool("yosys").unwrap();

    // Layer A + Layer C separation: containerized Debian/Ubuntu/Alpine tool runs on Fedora/Ubuntu/Arch/Rocky hosts
    for release in [
        "Fedora Linux 41 (Workstation Edition)",
        "Ubuntu 24.04.1 LTS",
        "Arch Linux",
        "Rocky Linux 9.5",
        "openSUSE Tumbleweed",
    ] {
        let host = HostTargetSpec::new(release, "amd64");
        let compat = assess_tool_compatibility(yosys, &host, None, None);
        assert!(
            compat.compatible,
            "Containerized tool `yosys` should remain compatible on host `{release}`, reasons: {:?}",
            compat.reasons
        );
    }

    // Tier 3 hosts (missing user namespaces or blocked OS tier) must be rejected
    let mut blocked_host = HostTargetSpec::new("Android", "arm64");
    blocked_host.support_tier = "tier3_unsupported_or_blocked".to_string();
    let blocked_compat = assess_tool_compatibility(yosys, &blocked_host, None, None);
    assert!(!blocked_compat.compatible);
    assert!(!blocked_compat.eligible_for_automated_update);

    // Libc constraint checks for native host binaries
    assert!(assess_host_binary_libc_compatibility("glibc", "musl").is_err());
    assert!(assess_host_binary_libc_compatibility("musl", "glibc").is_err());
    assert!(assess_host_binary_libc_compatibility("any", "musl").is_ok());
    assert!(assess_host_binary_libc_compatibility("musl", "musl").is_ok());

    // Host without user_namespaces fails tool requiring user_namespaces
    let mut no_userns = HostTargetSpec::new("Fedora Linux 41", "amd64");
    no_userns.user_namespaces_supported = false;
    let mut tool_with_caps = yosys.clone();
    tool_with_caps.platform_requirements = Some(CatalogPlatformRequirements {
        container_base_distro: Some("debian".into()),
        container_base_image: Some("docker.io/library/debian:trixie-slim".into()),
        required_libc: Some("glibc".into()),
        supported_host_distros: vec!["*".into()],
        required_kernel_capabilities: vec!["user_namespaces".into()],
    });
    let no_userns_compat = assess_tool_compatibility(&tool_with_caps, &no_userns, None, None);
    assert!(!no_userns_compat.compatible);
}

#[test]
fn p0_rejects_substring_image_reuse_synthetic_digests_and_stale_updates() {
    use tool_library::{extract_version_from_probe_output, inspect_single_tool_update};

    assert_eq!(
        extract_version_from_probe_output("Yosys 0.52 (git sha1 abcdef, g++ 14.2)\n"),
        Some("0.52".to_string())
    );
    assert_eq!(
        extract_version_from_probe_output("typst 0.15.1 (8aa5a7bf)\n"),
        Some("0.15.1".to_string())
    );

    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();

    // Seed row with synthetic digest "local-built" -> MUST NOT reuse!
    seed_installed(
        &conn,
        "yosys",
        "0.52",
        "localhost/cuprum-fpga:latest",
        "local-built",
    );
    let imgs = vec![LocalImageInfo {
        image_name: "localhost/cuprum-fpga-sibling:latest".into(),
        digest: Some("local-built".into()),
        size_bytes: Some(1024),
        architecture: Some(HostTargetSpec::default().architecture),
        os: Some("linux".into()),
        ..Default::default()
    }];
    let host = HostTargetSpec::default();
    let status = inspect_tool_status(&conn, &catalog, None, &imgs, &host, "yosys").unwrap();
    assert_eq!(status.action, InstallAction::InstallRequired);
    assert!(!status.verification_passed);

    // Same version must NOT report single-tool update candidate
    let now_ts = Utc::now().to_rfc3339();
    save_check_outcome(
        &conn,
        &ReleaseCheckOutcome {
            tool_id: "yosys".into(),
            status: ReleaseCheckStatus::NoNewVersion,
            installed_version: Some("0.52".into()),
            latest_available_version: Some("0.52".into()),
            last_verified_upstream_version: Some("0.52".into()),
            release_url: Some("https://github.com/YosysHQ/yosys/releases".into()),
            release_date: None,
            checksum_sha256: None,
            etag: None,
            last_modified: None,
            update_available: false,
            installation_changed: false,
            checked_at: now_ts.clone(),
            last_successful_check_at: Some(now_ts),
            message: Some("up to date".into()),
        },
    )
    .unwrap();
    assert!(
        inspect_single_tool_update(&conn, &catalog, None, &host, "yosys")
            .unwrap()
            .is_none()
    );
}

#[test]
fn p0_serializes_concurrent_tool_ops_and_preserves_prior_on_version_mismatch() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use tool_library::acquire_image_op_lock;

    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(Barrier::new(2));

    let mut handles = Vec::new();
    for _ in 0..2 {
        let a = Arc::clone(&active);
        let m = Arc::clone(&max_active);
        let b = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            b.wait();
            let _guard = acquire_image_op_lock("yosys-concurrency-test").expect("acquire lock");
            let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
            m.fetch_max(cur, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(80));
            a.fetch_sub(1, Ordering::SeqCst);
        }));
    }
    for h in handles {
        h.join().expect("thread join");
    }
    assert_eq!(
        max_active.load(Ordering::SeqCst),
        1,
        "Concurrent lock holders exceeded 1 — serialization failed!"
    );

    // Seed verified v0.52 row, then simulate failed upgrade -> prior row must remain untouched
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    seed_installed(
        &conn,
        "yosys",
        "0.52",
        "localhost/cuprum-tool-yosys:latest",
        "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    );
    let mut failing_prov = MockProvisioner::new(vec![]);
    failing_prov.fail_tools.insert("yosys".to_string());
    let host = HostTargetSpec::default();
    let err = install_tool_on_demand(
        &conn,
        &catalog,
        None,
        &mut failing_prov,
        &host,
        "yosys",
        Some("0.53"),
        true,
        None,
    );
    assert!(err.is_err());

    let preserved = get_installed_tool(&conn, "yosys").unwrap().unwrap();
    assert_eq!(preserved.installed_version.as_deref(), Some("0.52"));
    assert_eq!(
        preserved.image_digest.as_deref(),
        Some("sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
    );
    let hist = list_update_history(&conn, 10).unwrap();
    assert_eq!(hist[0].tool_id, "yosys");
    assert_eq!(hist[0].status, "failed_preserved_prior");
}
