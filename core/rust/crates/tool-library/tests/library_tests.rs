use chrono::{Duration, Utc};
use container_manager::LocalImageInfo;
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::PathBuf;
use tool_library::{
    build_startup_update_report, defer_tool_update, ensure_library_schema, execute_update_all,
    get_installed_tool, ignore_tool_version, inspect_tool_status, install_tool_on_demand,
    install_tool_with_options, list_update_history, upsert_installed_tool, CatalogToolRecord,
    HostTargetSpec, InstallAction, InstallationError, InstalledToolRow, ProvisionResult,
    ToolCatalog, ToolProvisioner,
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
            verification_passed: true,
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

    // Host mismatch flags incompatible update
    let arm_host = HostTargetSpec {
        debian_release: "debian-13-trixie".into(),
        architecture: "arm64".into(),
    };
    let rep_incompat = build_startup_update_report(&conn, &catalog, &arm_host, now).unwrap();
    assert!(rep_incompat.incompatible_updates >= 1);

    // Pretty Debian 13 OS-release name normalizes cleanly to debian-13-trixie
    let pretty_host = HostTargetSpec {
        debian_release: "Debian GNU/Linux 13 (trixie)".into(),
        architecture: "amd64".into(),
    };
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
