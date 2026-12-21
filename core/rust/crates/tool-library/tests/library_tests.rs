use container_manager::LocalImageInfo;
use jiff::{SignedDuration, Timestamp};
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
            ..Default::default()
        })
    }

    fn build_and_verify_tool_for_arch(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
        host: &HostTargetSpec,
    ) -> Result<ProvisionResult, InstallationError> {
        let mut res = self.build_and_verify_tool(tool, target_version)?;
        res.image_architecture = Some(host.canonical_arch().canonical_id().to_string());
        Ok(res)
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
    let yosys_ver = catalog
        .get_tool("yosys")
        .unwrap()
        .version
        .latest_available_version
        .as_deref()
        .unwrap_or("0.52");
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    seed_installed(
        &conn,
        "yosys",
        yosys_ver,
        "localhost/cuprum-fpga:latest",
        "sha256:fpga1",
    );

    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
    let mut prov = MockProvisioner::new(vec![LocalImageInfo {
        image_name: "localhost/cuprum-fpga:latest".into(),
        digest: Some("sha256:fpga1".into()),
        size_bytes: Some(1024),
        architecture: Some(host.architecture.clone()),
        os: Some("linux".into()),
        ..Default::default()
    }]);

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
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
    let now = Timestamp::now();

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
            started_at: now.to_string(),
            completed_at: Some(now.to_string()),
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
                checked_at: now.to_string(),
                last_successful_check_at: Some(now.to_string()),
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
            checked_at: now.to_string(),
            last_successful_check_at: Some(now.to_string()),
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
            checked_at: now.to_string(),
            last_successful_check_at: Some(now.to_string()),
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
            checked_at: now.to_string(),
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
    let arm_host = HostTargetSpec::simulated_capable("debian-13-trixie", "armhf");
    let rep_incompat = build_startup_update_report(&conn, &catalog, &arm_host, now).unwrap();
    assert!(rep_incompat.incompatible_updates >= 1);

    // Pretty Debian 13 OS-release name normalizes cleanly to debian-13-trixie
    let pretty_host = HostTargetSpec::simulated_capable("Debian GNU/Linux 13 (trixie)", "amd64");
    let compat = tool_library::assess_tool_compatibility(
        catalog.get_tool("yosys").unwrap(),
        &pretty_host,
        Some("0.52"),
        Some("0.53"),
    );
    assert!(compat.compatible);

    // Defer yosys & ignore verilator
    let defer_until = now
        .checked_add(SignedDuration::from_hours(72))
        .unwrap()
        .to_string();
    defer_tool_update(&conn, "yosys", &defer_until).unwrap();
    ignore_tool_version(&conn, "verilator", "5.036").unwrap();
    let rep_muted = build_startup_update_report(&conn, &catalog, &host, now).unwrap();
    assert_eq!(rep_muted.updates_available, 0);
}

#[test]
fn update_all_requires_confirmation_and_preserves_prior_on_partial_failure() {
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
    let now = Timestamp::now().to_string();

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
    // Explicitly model an amd64 workstation with GUI + userns for edition workflow checks
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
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

    // 1. On an incompatible arm64 host, Stage 0 architecture check blocks fail-closed BEFORE edition prompts
    let arm_host = HostTargetSpec::simulated_capable("debian-13-trixie", "arm64");
    let err_sel_arm = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &arm_host,
        "ovito",
        Some("3.18.0"),
        true,
        None,
        None,
        false,
    )
    .unwrap_err();
    assert!(matches!(
        err_sel_arm,
        InstallationError::Incompatible { .. }
    ));

    // On a compatible amd64 host, missing edition selection returns EditionSelectionRequired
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

    // Selecting Basic on arm64 still enforces architecture compatibility!
    let err_arm_compat = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &arm_host,
        "ovito",
        Some("3.18.0"),
        true,
        None,
        Some("basic"),
        false,
    )
    .unwrap_err();
    assert!(matches!(
        err_arm_compat,
        InstallationError::Incompatible { .. }
    ));

    // 2. Basic selected without license succeeds
    let installed_basic = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &host,
        "ovito",
        Some("3.17.2"),
        true,
        None,
        Some("basic"),
        false,
    )
    .unwrap();
    assert_eq!(installed_basic.installed_edition.as_deref(), Some("basic"));

    // 3. Re-invoking confirmed install without explicit edition when already installed requires explicit choice rather than silently switching
    let err_implicit_reinstall = install_tool_with_options(
        &conn, &catalog, None, &mut prov, &host, "ovito", None, true, None, None, false,
    )
    .unwrap_err();
    assert!(matches!(
        err_implicit_reinstall,
        InstallationError::EditionSelectionRequired { .. }
    ));

    // 4. Switching Basic -> Pro without license returns LicenseRequired and preserves Basic
    let err_switch_lic = install_tool_with_options(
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
    match err_switch_lic {
        InstallationError::LicenseRequired {
            sales_url, faq_url, ..
        } => {
            assert_eq!(sales_url.as_deref(), Some("https://www.ovito.org/sales/"));
            assert_eq!(faq_url.as_deref(), Some("https://www.ovito.org/faqs/"));
        }
        other => panic!("Expected LicenseRequired, got {other:?}"),
    }
    assert_eq!(
        get_installed_tool(&conn, "ovito")
            .unwrap()
            .unwrap()
            .installed_edition
            .as_deref(),
        Some("basic")
    );

    // 5. Failed edition switch Basic -> Pro (with license) preserves prior Basic version, image & edition!
    prov.fail_tools.insert("ovito".into());
    let err_failed_switch = install_tool_with_options(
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
        true,
    );
    assert!(err_failed_switch.is_err());
    let preserved_basic = get_installed_tool(&conn, "ovito").unwrap().unwrap();
    assert_eq!(preserved_basic.installed_version.as_deref(), Some("3.17.2"));
    assert_eq!(preserved_basic.installed_edition.as_deref(), Some("basic"));
    prov.fail_tools.remove("ovito");

    // 6. Successful licensed Basic -> Pro switch records "pro"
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

    // 7. Existing Pro upgrade via batch update preserves Pro edition & license activation!
    let now = Timestamp::now().to_string();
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
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
    let now = Timestamp::now();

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
                checked_at: now.to_string(),
                last_successful_check_at: Some(now.to_string()),
                message: None,
            },
        )
        .unwrap();
    }

    defer_tool_update(
        &conn,
        "yosys",
        &now.checked_add(SignedDuration::from_hours(24 * 7))
            .unwrap()
            .to_string(),
    )
    .unwrap();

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
    let arm_host = HostTargetSpec::simulated_capable("debian-13-trixie", "arm64");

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
    let amd_host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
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
    let now = Timestamp::now();
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");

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
            verified_at: Some(now.to_string()),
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
                checked_at: now.to_string(),
                last_successful_check_at: Some(now.to_string()),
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
    ] {
        let host = HostTargetSpec::simulated_capable(release, "amd64");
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
    let mut no_userns = HostTargetSpec::simulated_capable("Fedora Linux 41", "amd64");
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
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
    let imgs = vec![LocalImageInfo {
        image_name: "localhost/cuprum-fpga-sibling:latest".into(),
        digest: Some("local-built".into()),
        size_bytes: Some(1024),
        architecture: Some(host.architecture.clone()),
        os: Some("linux".into()),
        ..Default::default()
    }];
    let status = inspect_tool_status(&conn, &catalog, None, &imgs, &host, "yosys").unwrap();
    assert_eq!(status.action, InstallAction::InstallRequired);
    assert!(!status.verification_passed);

    // Same version must NOT report single-tool update candidate
    let now_ts = Timestamp::now().to_string();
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
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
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

#[test]
fn p0_b_eliminates_fabricated_linux_defaults_across_distros_and_unprobed_hosts() {
    use environment_engine::{
        default_tier1_tested_matrix, evaluate_architecture_probe, evaluate_linux_platform,
        InitSystemKind, KernelCapabilities, LibcInfo, RawArchitectureProbe, RawLinuxPlatformProbe,
    };
    use tool_library::assess_tool_compatibility;

    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let yosys = catalog.get_tool("yosys").unwrap();

    // 1. Unprobed Default MUST NOT fabricate Debian/APT/systemd/Tier-1 or true capabilities
    let def = HostTargetSpec::default();
    assert_eq!(def.distro_id, "unknown");
    assert_eq!(def.distro_family, "unknown");
    assert_eq!(def.debian_release, "unknown");
    assert_eq!(def.libc_kind, "unknown");
    assert_eq!(def.package_manager, "unknown");
    assert_eq!(def.init_system, "unknown");
    assert_eq!(def.architecture, "unknown");
    assert_eq!(def.support_tier, "tier3_unsupported_or_blocked");
    assert!(!def.user_namespaces_supported);
    assert!(!def.overlayfs_or_fuse_supported);
    assert!(!def.cgroups_v2_available);
    assert!(!def.network_namespace_supported);
    assert!(!def.gpu_present);
    assert!(!def.gui_display_available);
    assert!(!def.usb_bus_present);
    let def_compat = assess_tool_compatibility(yosys, &def, None, None);
    assert!(!def_compat.compatible);
    assert!(!def_compat.eligible_for_automated_update);

    // 2. Serde deserialization of partial JSON MUST default to unknown / false / Tier 3
    let partial: HostTargetSpec = serde_json::from_str("{}").unwrap();
    assert_eq!(partial.distro_id, "unknown");
    assert_eq!(partial.package_manager, "unknown");
    assert_eq!(partial.support_tier, "tier3_unsupported_or_blocked");
    assert!(!partial.user_namespaces_supported);

    // 3. Unrecognized distro MUST stay unknown & Tier 3 (never falls back to debian/apt)
    let unknown_host = HostTargetSpec::new("Exherbo Custom Rolling", "amd64");
    assert_eq!(unknown_host.distro_id, "unknown");
    assert_eq!(unknown_host.package_manager, "unknown");
    assert_eq!(unknown_host.support_tier, "tier3_unsupported_or_blocked");
    assert!(!unknown_host.user_namespaces_supported);
    assert!(!assess_tool_compatibility(yosys, &unknown_host, None, None).compatible);

    // 4. ArchitectureReport with unknown/linux-unavailable OS MUST NOT turn into debian-13-trixie
    let win_no_wsl_arch = evaluate_architecture_probe(
        &RawArchitectureProbe {
            host_os: "windows".into(),
            host_arch: "x86_64".into(),
            host_process_arch: "x86_64".into(),
            host_detection_method: "windows_api".into(),
            exec_os: "linux-unavailable".into(),
            exec_release: None,
            exec_kernel_arch: None,
            exec_dpkg_arch: None,
            exec_long_bit: None,
            exec_process_arch: None,
            exec_abi: "unknown".into(),
            cpu_capabilities: vec![],
            compiler_target_triple: None,
            container_runtime: Some("podman".into()),
            container_builder: None,
            container_host_arch: None,
            container_target_arch: None,
            container_emulation_enabled: false,
        },
        false,
    );
    let from_arch = HostTargetSpec::from_architecture_report(&win_no_wsl_arch);
    assert_eq!(from_arch.distro_id, "unknown");
    assert_eq!(from_arch.debian_release, "unknown");
    assert_eq!(from_arch.host_os, "windows");
    assert_eq!(from_arch.host_architecture, "amd64");
    assert_eq!(from_arch.execution_environment, "windows_host_without_wsl2");
    assert_eq!(from_arch.support_tier, "tier3_unsupported_or_blocked");
    assert!(!assess_tool_compatibility(yosys, &from_arch, None, None).compatible);

    // 5. Real probe evaluation matrix across distros, WSL2, Windows-without-WSL2, unknown arch, and missing kernel caps
    let full_kernel = KernelCapabilities {
        kernel_name: "Linux".into(),
        user_namespaces_enabled: Some(true),
        mount_namespace_supported: Some(true),
        pid_namespace_supported: Some(true),
        ipc_namespace_supported: Some(true),
        uid_gid_mapping_ok: true,
        subuid_configured: true,
        subgid_configured: true,
        cgroup_version: Some("v2".into()),
        cgroup_controllers: vec!["cpu".into(), "memory".into()],
        cgroup_delegation_ok: true,
        seccomp_supported: Some(true),
        seccomp_mode: Some(2),
        netns_supported: Some(true),
        overlayfs_supported: Some(true),
        fuse_overlayfs_available: true,
        dev_fuse_accessible: true,
        storage_fs_type: Some("ext4".into()),
        storage_fs_compatible: true,
        lsm_mode: Some("none".into()),
        podman_available: true,
        buildah_available: true,
        skopeo_available: true,
        rootless_podman_ok: true,
        buildah_functional_ok: true,
        gpu_present: false,
        gui_display_available: false,
        usb_bus_present: false,
        ..Default::default()
    };

    let matrix_cases = [
        (
            "debian",
            "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"",
            "apt-get",
            "glibc",
            false,
            "tier1_tested",
        ),
        (
            "ubuntu",
            "ID=ubuntu\nVERSION_ID=\"24.04\"\nPRETTY_NAME=\"Ubuntu 24.04 LTS\"",
            "apt-get",
            "glibc",
            false,
            "tier2_capability_compatible",
        ),
        (
            "fedora",
            "ID=fedora\nVERSION_ID=\"41\"\nPRETTY_NAME=\"Fedora Linux 41\"",
            "dnf",
            "glibc",
            false,
            "tier2_capability_compatible",
        ),
        (
            "rocky",
            "ID=rocky\nVERSION_ID=\"9.5\"\nPRETTY_NAME=\"Rocky Linux 9.5\"",
            "dnf",
            "glibc",
            false,
            "tier2_capability_compatible",
        ),
        (
            "arch",
            "ID=arch\nPRETTY_NAME=\"Arch Linux\"",
            "pacman",
            "glibc",
            false,
            "tier2_capability_compatible",
        ),
        (
            "alpine",
            "ID=alpine\nVERSION_ID=\"3.21\"\nPRETTY_NAME=\"Alpine Linux v3.21\"",
            "apk",
            "musl",
            false,
            "tier2_capability_compatible",
        ),
        (
            "gentoo",
            "ID=gentoo\nPRETTY_NAME=\"Gentoo Linux\"",
            "emerge",
            "glibc",
            false,
            "tier2_capability_compatible",
        ),
        (
            "debian",
            "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"",
            "apt-get",
            "glibc",
            true,
            "tier1_tested",
        ),
    ];

    for (expected_id, os_rel, pkg_bin, libc_kind, is_wsl, expected_tier) in matrix_cases {
        let plat = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: if is_wsl {
                "wsl2_linux".into()
            } else {
                "native_linux".into()
            },
            is_wsl2: is_wsl,
            wsl_distro_name: is_wsl.then(|| "Debian".into()),
            os_release_raw: os_rel.into(),
            android_or_chromeos_marker: None,
            machine_arch: "x86_64".into(),
            package_arch: Some("amd64".into()),
            cpu_capabilities: vec!["avx2".into()],
            available_package_bins: vec![pkg_bin.into()],
            libc: LibcInfo {
                kind: libc_kind.into(),
                version: Some("2.41".into()),
                detection_method: "probe".into(),
            },
            init_system: if expected_id == "alpine" {
                InitSystemKind::OpenRc
            } else {
                InitSystemKind::Systemd
            },
            kernel: full_kernel.clone(),
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        let arch = evaluate_architecture_probe(
            &RawArchitectureProbe {
                host_os: if is_wsl {
                    "windows".into()
                } else {
                    "linux".into()
                },
                host_arch: "x86_64".into(),
                host_process_arch: "x86_64".into(),
                host_detection_method: "uname".into(),
                exec_os: expected_id.into(),
                exec_release: Some("13".into()),
                exec_kernel_arch: Some("x86_64".into()),
                exec_dpkg_arch: Some("amd64".into()),
                exec_long_bit: Some(64),
                exec_process_arch: Some("x86_64".into()),
                exec_abi: "gnu".into(),
                cpu_capabilities: vec!["avx2".into()],
                compiler_target_triple: Some("x86_64-unknown-linux-gnu".into()),
                container_runtime: Some("podman".into()),
                container_builder: Some("buildah".into()),
                container_host_arch: Some("amd64".into()),
                container_target_arch: Some("amd64".into()),
                container_emulation_enabled: false,
            },
            false,
        );
        let spec = HostTargetSpec::from_platform_reports(&arch, &plat);
        assert_eq!(spec.distro_id, expected_id);
        assert_eq!(spec.support_tier, expected_tier);
        assert_eq!(
            spec.execution_environment,
            if is_wsl { "wsl2_linux" } else { "native_linux" }
        );
        assert!(assess_tool_compatibility(yosys, &spec, None, None).compatible);
    }

    // Unknown distro with empty os-release from platform report stays "unknown" (never "debian")
    let empty_plat = evaluate_linux_platform(&RawLinuxPlatformProbe {
        host_kind: "native_linux".into(),
        is_wsl2: false,
        wsl_distro_name: None,
        os_release_raw: String::new(),
        android_or_chromeos_marker: None,
        machine_arch: "riscv64".into(),
        package_arch: None,
        cpu_capabilities: vec![],
        available_package_bins: vec![],
        libc: LibcInfo {
            kind: "unknown".into(),
            version: None,
            detection_method: "none".into(),
        },
        init_system: InitSystemKind::Unknown,
        kernel: KernelCapabilities::default(),
        tier1_tested_matrix: default_tier1_tested_matrix(),
    });
    let empty_spec = HostTargetSpec::from_platform_reports(&win_no_wsl_arch, &empty_plat);
    assert_eq!(empty_spec.distro_id, "unknown");
    assert_eq!(empty_spec.support_tier, "tier3_unsupported_or_blocked");
    assert!(!empty_spec.user_namespaces_supported);

    // Missing kernel capabilities on otherwise valid Debian 13 downgrades to Tier 3 and fails tool compatibility
    let mut missing_caps = full_kernel;
    missing_caps.user_namespaces_enabled = Some(false);
    let blocked_plat = evaluate_linux_platform(&RawLinuxPlatformProbe {
        host_kind: "native_linux".into(),
        is_wsl2: false,
        wsl_distro_name: None,
        os_release_raw: "ID=debian\nVERSION_ID=\"13\"".into(),
        android_or_chromeos_marker: None,
        machine_arch: "x86_64".into(),
        package_arch: Some("amd64".into()),
        cpu_capabilities: vec![],
        available_package_bins: vec!["apt-get".into()],
        libc: LibcInfo {
            kind: "glibc".into(),
            version: Some("2.41".into()),
            detection_method: "ldd".into(),
        },
        init_system: InitSystemKind::Systemd,
        kernel: missing_caps,
        tier1_tested_matrix: default_tier1_tested_matrix(),
    });
    let blocked_arch = evaluate_architecture_probe(
        &RawArchitectureProbe {
            host_os: "linux".into(),
            host_arch: "x86_64".into(),
            host_process_arch: "x86_64".into(),
            host_detection_method: "uname".into(),
            exec_os: "debian".into(),
            exec_release: Some("13".into()),
            exec_kernel_arch: Some("x86_64".into()),
            exec_dpkg_arch: Some("amd64".into()),
            exec_long_bit: Some(64),
            exec_process_arch: Some("x86_64".into()),
            exec_abi: "gnu".into(),
            cpu_capabilities: vec![],
            compiler_target_triple: Some("x86_64-unknown-linux-gnu".into()),
            container_runtime: Some("podman".into()),
            container_builder: Some("buildah".into()),
            container_host_arch: Some("amd64".into()),
            container_target_arch: Some("amd64".into()),
            container_emulation_enabled: false,
        },
        false,
    );
    let blocked_spec = HostTargetSpec::from_platform_reports(&blocked_arch, &blocked_plat);
    assert_eq!(blocked_spec.support_tier, "tier3_unsupported_or_blocked");
    assert!(!blocked_spec.user_namespaces_supported);
    assert!(!assess_tool_compatibility(yosys, &blocked_spec, None, None).compatible);
}

struct ProbeOutputProvisioner {
    raw_output: Option<String>,
    local_images: Vec<LocalImageInfo>,
}

impl ToolProvisioner for ProbeOutputProvisioner {
    fn list_local_images(&mut self) -> Vec<LocalImageInfo> {
        self.local_images.clone()
    }

    fn build_and_verify_tool(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
    ) -> Result<ProvisionResult, InstallationError> {
        let eval = tool_library::evaluate_probe_version_outcome(
            tool,
            tool.verification_command.as_deref(),
            self.raw_output.as_deref(),
            0,
            target_version,
        )?;
        let img = format!(
            "{}:latest",
            tool.installation
                .container_image
                .as_deref()
                .unwrap_or("localhost/cuprum-fpga")
        );
        Ok(ProvisionResult {
            installed_version: eval.installed_version,
            container_image: img,
            image_digest: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .into(),
            image_id: Some(
                "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            ),
            manifest_digest: None,
            image_architecture: Some("amd64".into()),
            verification_passed: true,
            verified_version_output: self.raw_output.clone(),
            verification_axes: Some(tool_library::VerificationAxes {
                source: tool.verification_status.clone(),
                install: eval.install_axis,
                version: eval.version_axis,
                runtime: eval.runtime_axis,
                architecture: "architecture_verified".into(),
                hardware: "hardware_not_tested".into(),
                license: "open_or_confirmed".into(),
                probe_command: tool.verification_command.clone(),
                probe_exit_code: Some(0),
                probe_output_excerpt: eval.excerpt,
            }),
            notes: "probe output provisioner".into(),
            ..Default::default()
        })
    }
}

#[test]
fn p0_c_enforces_measured_version_verification_and_persists_full_axes() {
    use tool_library::{
        evaluate_probe_version_outcome, extract_version_from_tool_probe, list_available_updates,
        VerificationAxes,
    };

    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let yosys = catalog.get_tool("yosys").unwrap();
    let mut ngspice = catalog.get_tool("ngspice").unwrap().clone();

    // 1. Matching measured version
    let ok_match = evaluate_probe_version_outcome(
        yosys,
        Some("yosys -V"),
        Some("Yosys 0.52 (git sha1 abc123)\n"),
        0,
        Some("0.52"),
    )
    .unwrap();
    assert_eq!(ok_match.installed_version.as_deref(), Some("0.52"));
    assert_eq!(ok_match.version_axis, "version_verified");
    assert_eq!(ok_match.install_axis, "installation_verified");
    assert_eq!(ok_match.runtime_axis, "runtime_verified");

    // 2. Older measured version when requested newer fails closed
    let err_older = evaluate_probe_version_outcome(
        yosys,
        Some("yosys -V"),
        Some("Yosys 0.50\n"),
        0,
        Some("0.52"),
    )
    .unwrap_err();
    assert!(matches!(
        err_older,
        InstallationError::VerificationFailed { .. }
    ));

    // 3. Newer measured version when requested older fails closed; unpinned records actual measured
    let err_newer = evaluate_probe_version_outcome(
        yosys,
        Some("yosys -V"),
        Some("Yosys 0.55\n"),
        0,
        Some("0.52"),
    )
    .unwrap_err();
    assert!(matches!(
        err_newer,
        InstallationError::VerificationFailed { .. }
    ));
    let unpinned_newer =
        evaluate_probe_version_outcome(yosys, Some("yosys -V"), Some("Yosys 0.55\n"), 0, None)
            .unwrap();
    assert_eq!(unpinned_newer.installed_version.as_deref(), Some("0.55"));
    assert_eq!(unpinned_newer.version_axis, "version_verified");

    // 4. Empty/missing output on unpinned stays None / version_unverified (never catalog fallback); fails on pinned
    let unpinned_empty =
        evaluate_probe_version_outcome(yosys, Some("yosys -V"), Some(""), 0, None).unwrap();
    assert_eq!(unpinned_empty.installed_version, None);
    assert_eq!(unpinned_empty.version_axis, "version_unverified");
    assert_eq!(unpinned_empty.update_state, "version_unverified");
    let pinned_empty =
        evaluate_probe_version_outcome(yosys, Some("yosys -V"), Some(""), 0, Some("0.52"))
            .unwrap_err();
    assert!(matches!(
        pinned_empty,
        InstallationError::VerificationFailed { .. }
    ));

    // 5. Malformed / unparseable banner without version token never falls back to requested or catalog
    let unpinned_malformed = evaluate_probe_version_outcome(
        yosys,
        Some("yosys -V"),
        Some("Installation ready — banner stripped"),
        0,
        None,
    )
    .unwrap();
    assert_eq!(unpinned_malformed.installed_version, None);
    assert_eq!(unpinned_malformed.version_axis, "version_unverified");
    let pinned_malformed = evaluate_probe_version_outcome(
        yosys,
        Some("yosys -V"),
        Some("Installation ready — banner stripped"),
        0,
        Some("0.52"),
    )
    .unwrap_err();
    assert!(matches!(
        pinned_malformed,
        InstallationError::VerificationFailed { .. }
    ));

    // 6. Non-zero exit code fails closed even if stdout mentions a version
    let err_exit = evaluate_probe_version_outcome(
        yosys,
        Some("yosys -V"),
        Some("Yosys 0.52\nsegfault"),
        139,
        None,
    )
    .unwrap_err();
    assert!(matches!(
        err_exit,
        InstallationError::VerificationFailed { .. }
    ));

    // 7. Tool-specific version extraction rule handles single-token version banners cleanly
    assert_eq!(
        extract_version_from_tool_probe(&ngspice, "****** ngspice-43 : Circuit Simulator"),
        None
    );
    ngspice.version.version_extraction_rule = Some("prefix:ngspice-".into());
    assert_eq!(
        extract_version_from_tool_probe(&ngspice, "****** ngspice-43 : Circuit Simulator"),
        Some("43".into())
    );

    // 8. End-to-end DB persistence:
    //    (a) Unpinned install where live binary prints "0.50" while catalog has "0.52" persists "0.50" + update_available=true
    let conn = Connection::open_in_memory().unwrap();
    ensure_library_schema(&conn).unwrap();
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
    let mut prov_old_live = ProbeOutputProvisioner {
        raw_output: Some("Yosys 0.50 (debian-apt)".into()),
        local_images: vec![],
    };
    let summary_diff = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov_old_live,
        &host,
        "yosys",
        None,
        true,
        None,
        None,
        false,
    )
    .unwrap();
    assert_eq!(summary_diff.installed_version.as_deref(), Some("0.50"));
    assert_eq!(
        summary_diff.version_verification_status.as_deref(),
        Some("version_verified")
    );
    assert!(summary_diff.verification_passed);
    let stored = get_installed_tool(&conn, "yosys").unwrap().unwrap();
    assert_eq!(stored.installed_version.as_deref(), Some("0.50"));
    assert_eq!(stored.approved_version.as_deref(), Some("0.50"));
    assert_eq!(
        stored.verified_version_output.as_deref(),
        Some("Yosys 0.50 (debian-apt)")
    );
    let ax: VerificationAxes =
        serde_json::from_str(stored.verification_status_json.as_deref().unwrap()).unwrap();
    assert_eq!(ax.install, "installation_verified");
    assert_eq!(ax.runtime, "runtime_verified");
    assert_eq!(ax.version, "version_verified");

    //    (b) Unpinned install with unparseable output stores installed_version=None + version_unverified, excluded from automated batch updates
    let mut prov_unparsed = ProbeOutputProvisioner {
        raw_output: Some("verilator binary invoked ok".into()),
        local_images: vec![],
    };
    let summary_unverified = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov_unparsed,
        &host,
        "verilator",
        None,
        true,
        None,
        None,
        false,
    )
    .unwrap();
    assert_eq!(summary_unverified.installed_version, None);
    assert!(!summary_unverified.verification_passed);
    assert_eq!(
        summary_unverified.version_verification_status.as_deref(),
        Some("version_unverified")
    );
    let stored_unv = get_installed_tool(&conn, "verilator").unwrap().unwrap();
    assert_eq!(stored_unv.installed_version, None);
    assert_eq!(stored_unv.update_state, "version_unverified");

    let plan = list_available_updates(&conn, &catalog, None, &host, &[]).unwrap();
    assert!(plan
        .excluded_or_ineligible
        .iter()
        .any(|c| c.tool_id == "verilator" && !c.eligible));
    assert!(!plan
        .eligible_updates
        .iter()
        .any(|c| c.tool_id == "verilator"));
}

struct ConfigurableProvisioner {
    result: tool_library::ProvisionResult,
}

impl ToolProvisioner for ConfigurableProvisioner {
    fn list_local_images(&mut self) -> Vec<LocalImageInfo> {
        vec![]
    }

    fn build_and_verify_tool(
        &mut self,
        _tool: &CatalogToolRecord,
        _target_version: Option<&str>,
    ) -> Result<tool_library::ProvisionResult, InstallationError> {
        Ok(self.result.clone())
    }
}

#[test]
fn p1_5_transactional_install_atomic_rollback_and_unknown_metadata_preservation() {
    let conn = Connection::open_in_memory().expect("sqlite");
    ensure_library_schema(&conn).expect("schema");
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let mut host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
    // Unknown host_architecture must remain NULL rather than fabricating target_arch
    host.host_architecture = "unknown".to_string();

    // 1. Failed verification_passed=false NEVER writes tool_installations, installed_tools, or container_images
    let mut fail_prov = ConfigurableProvisioner {
        result: tool_library::ProvisionResult {
            installed_version: Some("0.50".to_string()),
            container_image: "localhost:5000/cuprum-fpga:0.50".to_string(),
            image_digest: "sha256:fail1".to_string(),
            image_architecture: Some("amd64".to_string()),
            verification_passed: false,
            notes: "probe exited 1".to_string(),
            ..Default::default()
        },
    };
    let fail_err = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut fail_prov,
        &host,
        "yosys",
        None,
        true,
        None,
        None,
        false,
    )
    .expect_err("verification_passed=false must fail");
    assert!(matches!(
        fail_err,
        InstallationError::VerificationFailed { .. }
    ));
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM tool_installations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM installed_tools", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM container_images", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );

    // 2. Atomic rollback across tool_installations + installed_tools if container_images fails
    conn.execute_batch(
        "CREATE TRIGGER abort_container_img BEFORE INSERT ON container_images
         BEGIN SELECT RAISE(ABORT, 'injected container_images failure'); END;",
    )
    .expect("create abort trigger");
    let mut ok_prov = ConfigurableProvisioner {
        result: tool_library::ProvisionResult {
            installed_version: Some("0.50".to_string()),
            container_image: "localhost:5000/cuprum-fpga:0.50".to_string(),
            image_digest: "sha256:gooddigest050".to_string(),
            image_id: Some("sha256:gooddigest050".to_string()),
            image_architecture: Some("amd64".to_string()),
            container_size_bytes: None,
            container_runtime_version: None,
            verification_passed: true,
            verified_version_output: Some("Yosys 0.50".to_string()),
            ..Default::default()
        },
    };
    let tx_err = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut ok_prov,
        &host,
        "yosys",
        None,
        true,
        None,
        None,
        false,
    )
    .expect_err("trigger failure must roll back entire transaction");
    assert!(tx_err
        .to_string()
        .contains("injected container_images failure"));
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM tool_installations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM installed_tools", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    conn.execute_batch("DROP TRIGGER abort_container_img;")
        .unwrap();

    // 3. Successful install commits tool_installations, installed_tools, and container_images atomically,
    // splits registry-port image tag properly, and preserves NULL size_bytes & host_architecture=NULL.
    let ok = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut ok_prov,
        &host,
        "yosys",
        None,
        true,
        None,
        None,
        false,
    )
    .expect("atomic install succeeds");
    assert!(ok.installed);
    let inst_ver: String = conn
        .query_row(
            "SELECT installed_version FROM installed_tools WHERE tool_id = 'yosys'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(inst_ver, "0.50");
    let (img_name, img_tag, img_size): (String, String, Option<i64>) = conn
        .query_row(
            "SELECT image_name, tag, size_bytes FROM container_images WHERE digest = 'sha256:gooddigest050'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(img_name, "localhost:5000/cuprum-fpga");
    assert_eq!(img_tag, "0.50");
    assert_eq!(img_size, None, "unknown container size must remain NULL");
    let stored = get_installed_tool(&conn, "yosys").unwrap().unwrap();
    assert_eq!(stored.host_architecture, None);
    assert_eq!(stored.execution_architecture.as_deref(), Some("amd64"));
}

#[test]
fn p1_5_proprietary_blocked_at_catalog_planning_and_install_and_independent_arch_checks() {
    let conn = Connection::open_in_memory().expect("sqlite");
    ensure_library_schema(&conn).expect("schema");
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let saleae = catalog.get_tool("saleae_logic").expect("saleae_logic");
    assert_eq!(saleae.installation.container_image, None);
    assert_eq!(saleae.installation.container_digest, None);

    let host_amd64 = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");
    let st_saleae =
        inspect_tool_status(&conn, &catalog, None, &[], &host_amd64, "saleae_logic").unwrap();
    assert!(
        !st_saleae.compatible,
        "proprietary tool must fail install planning"
    );
    assert!(
        st_saleae
            .compatibility_reasons
            .iter()
            .any(|r| r.contains("Proprietary software")),
        "{:?}",
        st_saleae.compatibility_reasons
    );
    let mut mock_prov = MockProvisioner::new(vec![]);
    let inst_err = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut mock_prov,
        &host_amd64,
        "saleae_logic",
        None,
        true,
        None,
        None,
        false,
    )
    .expect_err("proprietary install must be rejected");
    assert!(matches!(inst_err, InstallationError::Incompatible { .. }));

    // Independent arm64 vs amd64 host & tool asset check
    let host_arm64 = HostTargetSpec::simulated_capable("debian-13-trixie", "arm64");
    let yosys_arm64 =
        inspect_tool_status(&conn, &catalog, None, &[], &host_arm64, "yosys").unwrap();
    assert!(yosys_arm64.compatible);
    let yosys_inst_arm = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut ConfigurableProvisioner {
            result: tool_library::ProvisionResult {
                installed_version: Some("0.50".to_string()),
                container_image: "localhost/cuprum-fpga:latest".to_string(),
                image_digest: "sha256:arm64digest".to_string(),
                image_architecture: Some("arm64".to_string()),
                verification_passed: true,
                verified_version_output: Some("Yosys 0.50".to_string()),
                ..Default::default()
            },
        },
        &host_arm64,
        "yosys",
        None,
        true,
        None,
        None,
        false,
    )
    .unwrap();
    assert!(yosys_inst_arm.installed);
    let row_arm = get_installed_tool(&conn, "yosys").unwrap().unwrap();
    assert_eq!(row_arm.target_architecture.as_deref(), Some("arm64"));
    assert_eq!(row_arm.image_architecture.as_deref(), Some("arm64"));
    assert_eq!(row_arm.package_architecture.as_deref(), Some("arm64"));
}

struct LifecycleTestProvisioner {
    versions: std::collections::HashMap<String, tool_library::ProvisionResult>,
    removed_images: Vec<String>,
}

impl ToolProvisioner for LifecycleTestProvisioner {
    fn list_local_images(&mut self) -> Vec<LocalImageInfo> {
        vec![]
    }

    fn build_and_verify_tool(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
    ) -> Result<tool_library::ProvisionResult, InstallationError> {
        let key = format!("{}:{}", tool.id, target_version.unwrap_or("default"));
        Ok(self
            .versions
            .get(&key)
            .or_else(|| self.versions.get(&tool.id))
            .cloned()
            .unwrap_or_else(|| tool_library::ProvisionResult {
                installed_version: target_version
                    .map(str::to_string)
                    .or_else(|| Some("1.0.0".into())),
                container_image: format!(
                    "localhost/cuprum-tool-{}:latest",
                    tool.id.replace('_', "-")
                ),
                image_digest: "sha256:aaa111".into(),
                image_architecture: Some("amd64".into()),
                verification_passed: true,
                verified_version_output: Some(format!(
                    "{} {}",
                    tool.id,
                    target_version.unwrap_or("1.0.0")
                )),
                ..Default::default()
            }))
    }

    fn remove_tool_image(&mut self, image_ref: &str) -> Result<(), InstallationError> {
        self.removed_images.push(image_ref.to_string());
        Ok(())
    }

    fn restore_tool_backup_image(
        &mut self,
        backup_ref: &str,
        target_ref: &str,
        tool: &CatalogToolRecord,
        _target_version: Option<&str>,
        _host: &HostTargetSpec,
    ) -> Result<tool_library::ProvisionResult, InstallationError> {
        let Some(mut prev) = self.versions.get(&format!("{}:v1", tool.id)).cloned() else {
            return Err(InstallationError::RollbackUnavailable {
                tool_id: tool.id.clone(),
                reason: format!("Missing backup snapshot `{backup_ref}`"),
            });
        };
        prev.container_image = target_ref.to_string();
        prev.notes = format!("Restored `{target_ref}` from `{backup_ref}`");
        Ok(prev)
    }
}

#[test]
fn p1_5_uninstall_dependency_guard_and_post_commit_rollback_lifecycle() {
    let conn = Connection::open_in_memory().expect("sqlite");
    ensure_library_schema(&conn).expect("schema");
    let catalog = ToolCatalog::load_from_repo_root(&repo_root()).unwrap();
    let host = HostTargetSpec::simulated_capable("debian-13-trixie", "amd64");

    // Pick a real tool and a dependent tool from catalog.
    let parent_tool = catalog
        .tools
        .iter()
        .find(|t| {
            !t.dependencies.is_empty()
                && !t
                    .proprietary_restrictions
                    .as_ref()
                    .is_some_and(|p| p.is_proprietary && !p.redistribution_allowed)
                && t.compatibility
                    .architectures
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case("amd64") || a.eq_ignore_ascii_case("x86_64"))
                && t.dependencies.iter().any(|d| {
                    catalog.get_tool(d).is_ok_and(|dt| {
                        !dt.proprietary_restrictions
                            .as_ref()
                            .is_some_and(|p| p.is_proprietary && !p.redistribution_allowed)
                            && dt.compatibility.architectures.iter().any(|a| {
                                a.eq_ignore_ascii_case("amd64") || a.eq_ignore_ascii_case("x86_64")
                            })
                    })
                })
        })
        .expect("catalog dependency pair")
        .id
        .clone();
    let base_tool = catalog
        .get_tool(&parent_tool)
        .unwrap()
        .dependencies
        .iter()
        .find(|d| catalog.get_tool(d).is_ok())
        .unwrap()
        .clone();

    let mut prov = LifecycleTestProvisioner {
        versions: std::collections::HashMap::from([
            (
                format!("{base_tool}:v1"),
                tool_library::ProvisionResult {
                    installed_version: Some("1.0.0".into()),
                    container_image: format!(
                        "localhost/cuprum-tool-{}:latest",
                        base_tool.replace('_', "-")
                    ),
                    image_digest: "sha256:base_v1_digest".into(),
                    image_architecture: Some("amd64".into()),
                    verification_passed: true,
                    verified_version_output: Some(format!("{base_tool} 1.0.0")),
                    ..Default::default()
                },
            ),
            (
                format!("{base_tool}:1.0.0"),
                tool_library::ProvisionResult {
                    installed_version: Some("1.0.0".into()),
                    container_image: format!(
                        "localhost/cuprum-tool-{}:latest",
                        base_tool.replace('_', "-")
                    ),
                    image_digest: "sha256:base_v1_digest".into(),
                    image_architecture: Some("amd64".into()),
                    verification_passed: true,
                    verified_version_output: Some(format!("{base_tool} 1.0.0")),
                    ..Default::default()
                },
            ),
            (
                format!("{base_tool}:2.0.0"),
                tool_library::ProvisionResult {
                    installed_version: Some("2.0.0".into()),
                    container_image: format!(
                        "localhost/cuprum-tool-{}:latest",
                        base_tool.replace('_', "-")
                    ),
                    image_digest: "sha256:base_v2_digest".into(),
                    image_architecture: Some("amd64".into()),
                    verification_passed: true,
                    verified_version_output: Some(format!("{base_tool} 2.0.0")),
                    ..Default::default()
                },
            ),
        ]),
        removed_images: vec![],
    };

    // 1. Install base tool v1, then upgrade to v2
    let v1_sum = install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &host,
        &base_tool,
        Some("1.0.0"),
        true,
        None,
        None,
        false,
    )
    .unwrap();
    assert!(matches!(
        v1_sum.lifecycle_state,
        Some(
            tool_library::ToolLifecycleState::Installed
                | tool_library::ToolLifecycleState::Outdated
        )
    ));
    assert!(v1_sum.verification_level.unwrap_or(0) >= 3);

    install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &host,
        &base_tool,
        Some("2.0.0"),
        true,
        None,
        None,
        false,
    )
    .unwrap();
    assert_eq!(
        get_installed_tool(&conn, &base_tool)
            .unwrap()
            .unwrap()
            .image_digest
            .as_deref(),
        Some("sha256:base_v2_digest")
    );

    // 2. Post-commit rollback restores v1 version & digest
    let rb = tool_library::rollback_tool(&conn, &catalog, None, &mut prov, &host, &base_tool, true)
        .unwrap();
    assert!(rb.executed);
    assert_eq!(rb.current_version.as_deref(), Some("1.0.0"));
    assert_eq!(rb.target_digest.as_deref(), Some("sha256:base_v1_digest"));
    assert_eq!(
        get_installed_tool(&conn, &base_tool)
            .unwrap()
            .unwrap()
            .image_digest
            .as_deref(),
        Some("sha256:base_v1_digest")
    );

    // 3. Install dependent tool -> uninstalling base_tool without force must fail
    install_tool_with_options(
        &conn,
        &catalog,
        None,
        &mut prov,
        &host,
        &parent_tool,
        None,
        true,
        None,
        None,
        false,
    )
    .unwrap();
    let blocked = tool_library::uninstall_tool(
        &conn, &catalog, None, &mut prov, &base_tool, true, false, true,
    )
    .expect_err("uninstall must block while reverse dependent is installed");
    assert!(matches!(
        blocked,
        InstallationError::ReverseDependencyBlocked { .. }
    ));

    // 4. Active job in jobs table must block even force uninstall
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS jobs (job_id TEXT PRIMARY KEY, tool_id TEXT NOT NULL, state TEXT NOT NULL);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO jobs (job_id, tool_id, state) VALUES ('j1', ?1, 'RUNNING')",
        rusqlite::params![&parent_tool],
    )
    .unwrap();
    let active_blocked = tool_library::uninstall_tool(
        &conn,
        &catalog,
        None,
        &mut prov,
        &parent_tool,
        true,
        true,
        true,
    )
    .expect_err("active running job must block uninstall");
    assert!(matches!(
        active_blocked,
        InstallationError::ActiveJobsBlocked { .. }
    ));

    // 5. Complete job -> clean uninstall parent then base
    conn.execute(
        "UPDATE jobs SET state = 'COMPLETED' WHERE job_id = 'j1'",
        [],
    )
    .unwrap();
    let un_parent = tool_library::uninstall_tool(
        &conn,
        &catalog,
        None,
        &mut prov,
        &parent_tool,
        true,
        false,
        true,
    )
    .unwrap();
    assert!(un_parent.executed && un_parent.removed_db_record && un_parent.removed_image);
    let un_base = tool_library::uninstall_tool(
        &conn, &catalog, None, &mut prov, &base_tool, true, false, true,
    )
    .unwrap();
    assert_eq!(
        un_base.lifecycle_state,
        tool_library::ToolLifecycleState::Uninstalled
    );
    assert!(get_installed_tool(&conn, &base_tool).unwrap().is_none());
}
