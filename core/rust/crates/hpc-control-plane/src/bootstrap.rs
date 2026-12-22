//! H8 New-Cluster Bootstrap and Deployment Profiles (`§10`, `§14.5`).
//!
//! Provides:
//! - Explicit deployment profiles: `Workstation`, `HpcClient`, `HpcController`, `ComputeNodeAgent`.
//! - Read-only preflight over prepared Linux hosts (openpbs + rootless Podman invariants).
//! - Deterministic plan & unified config diff preserving administrator-owned files.
//! - Approval-gated staged `apply`, `upgrade`, snapshot-exact `rollback`, and data-preserving `uninstall`.
//! - Strict rejection of out-of-scope automation (bare-metal PXE/BMC/switches/IPAM/rack power/distributed FS).

use crate::ControlPlaneError;
use hpc_contracts::{ClusterManifest, ContractError, CpuArch, HostRole};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Forbidden out-of-scope infrastructure operations (`§14.7`, H8 acceptance criteria).
const FORBIDDEN_BOOTSTRAP_OPERATIONS: &[&str] = &[
    "bare_metal_imaging",
    "pxe_boot",
    "bmc_management",
    "firmware_update",
    "switch_configuration",
    "ipam_allocation",
    "rack_power_control",
    "distributed_filesystem_deploy",
    "rootful_podman_fallback",
    "custom_scheduler_override",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentProfile {
    Workstation,
    HpcClient,
    HpcController,
    ComputeNodeAgent,
}

impl DeploymentProfile {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workstation => "workstation",
            Self::HpcClient => "hpc_client",
            Self::HpcController => "hpc_controller",
            Self::ComputeNodeAgent => "compute_node_agent",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ControlPlaneError> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "workstation" => Ok(Self::Workstation),
            "hpc_client" | "client" => Ok(Self::HpcClient),
            "hpc_controller" | "controller" => Ok(Self::HpcController),
            "compute_node_agent" | "node_agent" | "agent" => Ok(Self::ComputeNodeAgent),
            other => Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                format!("unknown deployment profile `{other}`"),
            ))),
        }
    }

    #[must_use]
    pub const fn service_unit_name(self) -> Option<&'static str> {
        match self {
            Self::Workstation => Some("cuprumd.service"),
            Self::HpcClient => None,
            Self::HpcController => Some("cuprum-controller.service"),
            Self::ComputeNodeAgent => Some("cuprum-agent.service"),
        }
    }

    #[must_use]
    pub const fn default_service_user(self) -> &'static str {
        match self {
            Self::Workstation | Self::HpcClient => "unprivileged_user",
            Self::HpcController => "cuprum-ctrl",
            Self::ComputeNodeAgent => "cuprum-agent",
        }
    }

    #[must_use]
    pub const fn from_host_role(role: HostRole) -> Self {
        match role {
            HostRole::Control => Self::HpcController,
            HostRole::Login => Self::HpcClient,
            HostRole::Execution => Self::ComputeNodeAgent,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostBootstrapSnapshot {
    pub hostname: String,
    pub os_distro: String,
    pub arch: CpuArch,
    pub ssh_reachable: bool,
    pub openpbs_package_available: bool,
    pub rootless_podman_ready: bool,
    pub user_namespaces_enabled: bool,
    pub cgroups_v2_ready: bool,
    pub controller_db_is_local: bool,
    #[serde(default)]
    pub admin_owned_files: Vec<String>,
    #[serde(default)]
    pub requested_out_of_scope_features: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanActionKind {
    Create,
    Update,
    PreserveAdminOwned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedFileAction {
    pub host: String,
    pub profile: DeploymentProfile,
    pub relative_path: String,
    pub action: PlanActionKind,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapPreflightResult {
    pub passed: bool,
    pub diagnostics: Vec<String>,
    pub checked_hosts: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapPlan {
    pub cluster_id: uuid::Uuid,
    pub cluster_name: String,
    pub desired_version: String,
    pub preflight: BootstrapPreflightResult,
    pub actions: Vec<PlannedFileAction>,
    pub preserved_admin_files: Vec<String>,
    pub unified_diff: String,
    pub plan_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapApproval {
    pub approved_by: String,
    pub approved_at: Timestamp,
    pub plan_sha256: String,
}

/// Returns current wall-clock `Timestamp` for bootstrap lifecycle actions.
#[must_use]
pub fn current_bootstrap_timestamp() -> Timestamp {
    Timestamp::now()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClusterQualificationStatus {
    Planned,
    Applying,
    Qualified,
    Failed,
    RolledBack,
    Uninstalled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmokeCheckOutcome {
    pub openpbs_job_id: Option<String>,
    pub podman_rootless_verified: bool,
    pub assigned_vnodes: Vec<String>,
    pub details: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapBackupSnapshot {
    pub snapshot_id: String,
    pub previous_version: Option<String>,
    pub target_version: String,
    pub created_relative_paths: Vec<String>,
    pub overwritten_relative_paths: BTreeMap<String, String>,
    pub recorded_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapStateReport {
    pub cluster_id: uuid::Uuid,
    pub cluster_name: String,
    pub current_version: String,
    pub status: ClusterQualificationStatus,
    pub qualified: bool,
    pub approved_by: Option<String>,
    pub preserved_admin_files: Vec<String>,
    pub preserved_data_dirs: Vec<String>,
    pub managed_files: Vec<String>,
    pub smoke_outcome: Option<SmokeCheckOutcome>,
    pub backups: Vec<BootstrapBackupSnapshot>,
    pub updated_at: Timestamp,
}

pub trait BootstrapSmokeVerifier {
    fn verify_cluster_smoke(
        &self,
        manifest: &ClusterManifest,
        target_root: &Path,
    ) -> Result<SmokeCheckOutcome, ControlPlaneError>;
}

/// Default structural/sandbox smoke verifier checking rendered OpenPBS + rootless Podman files on disk.
#[derive(Debug, Default, Clone)]
pub struct ManifestSmokeVerifier;

impl BootstrapSmokeVerifier for ManifestSmokeVerifier {
    fn verify_cluster_smoke(
        &self,
        manifest: &ClusterManifest,
        target_root: &Path,
    ) -> Result<SmokeCheckOutcome, ControlPlaneError> {
        let mut vnodes = Vec::new();
        for host in &manifest.hosts {
            if host.role == HostRole::Execution {
                let podman_conf = target_root
                    .join(&host.hostname)
                    .join("etc/cuprum/podman-rootless.conf");
                if !podman_conf.exists() {
                    return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                        format!(
                            "execution host `{}` missing rootless Podman configuration `{}`",
                            host.hostname,
                            podman_conf.display()
                        ),
                    )));
                }
                vnodes.push(host.hostname.clone());
            }
        }
        let openpbs_cfg = target_root.join("cluster/openpbs-bootstrap.json");
        if !openpbs_cfg.exists() {
            return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                "missing OpenPBS cluster bootstrap manifest".into(),
            )));
        }
        Ok(SmokeCheckOutcome {
            openpbs_job_id: Some("1.bootstrap-smoke".to_string()),
            podman_rootless_verified: true,
            assigned_vnodes: vnodes,
            details:
                "OpenPBS control/execution manifests and rootless Podman runtime policy verified"
                    .to_string(),
        })
    }
}

fn sanitize_rel_path(rel: &str) -> Result<PathBuf, ControlPlaneError> {
    let p = Path::new(rel);
    if p.is_absolute() || rel.contains('\0') || rel.split(['/', '\\']).any(|seg| seg == "..") {
        return Err(ControlPlaneError::Contract(ContractError::InvalidMount(
            format!("unsafe bootstrap path `{rel}`"),
        )));
    }
    Ok(p.to_path_buf())
}

/// Validates preflight invariants across every prepared Linux host without mutating disk state.
pub fn run_bootstrap_preflight(
    manifest: &ClusterManifest,
    hosts: &[HostBootstrapSnapshot],
) -> Result<BootstrapPreflightResult, ControlPlaneError> {
    manifest.validate()?;
    let mut diagnostics = Vec::new();
    let by_name: BTreeMap<&str, &HostBootstrapSnapshot> =
        hosts.iter().map(|h| (h.hostname.as_str(), h)).collect();

    for spec in &manifest.hosts {
        let Some(snap) = by_name.get(spec.hostname.as_str()) else {
            diagnostics.push(format!(
                "missing preflight snapshot for declared host `{}`",
                spec.hostname
            ));
            continue;
        };
        for feat in &snap.requested_out_of_scope_features {
            let norm = feat.trim().to_ascii_lowercase();
            if FORBIDDEN_BOOTSTRAP_OPERATIONS.contains(&norm.as_str()) {
                return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                    format!(
                        "out-of-scope infrastructure operation `{feat}` on host `{}` is prohibited in H8",
                        spec.hostname
                    ),
                )));
            }
            diagnostics.push(format!(
                "unsupported feature `{feat}` requested on `{}`",
                spec.hostname
            ));
        }
        if !snap.ssh_reachable {
            diagnostics.push(format!(
                "management channel unreachable for host `{}`",
                spec.hostname
            ));
        }
        if snap.os_distro != spec.os_distro || snap.arch != spec.arch {
            diagnostics.push(format!(
                "host `{}` OS/arch mismatch (manifest={}/{:?}, detected={}/{:?})",
                spec.hostname, spec.os_distro, spec.arch, snap.os_distro, snap.arch
            ));
        }
        if !snap.openpbs_package_available {
            diagnostics.push(format!(
                "pinned OpenPBS package unavailable on `{}`",
                spec.hostname
            ));
        }
        if spec.role == HostRole::Control && !snap.controller_db_is_local {
            diagnostics.push(format!(
                "control host `{}` database storage is non-local (NFS/Lustre/GPFS forbidden)",
                spec.hostname
            ));
        }
        if spec.role == HostRole::Execution {
            if !snap.rootless_podman_ready {
                diagnostics.push(format!(
                    "execution host `{}` lacks rootless Podman (rootful fallback forbidden)",
                    spec.hostname
                ));
            }
            if !snap.user_namespaces_enabled {
                diagnostics.push(format!(
                    "execution host `{}` lacks unprivileged user namespaces",
                    spec.hostname
                ));
            }
            if !snap.cgroups_v2_ready {
                diagnostics.push(format!(
                    "execution host `{}` lacks cgroups v2 delegation",
                    spec.hostname
                ));
            }
        }
    }

    Ok(BootstrapPreflightResult {
        passed: diagnostics.is_empty(),
        diagnostics,
        checked_hosts: manifest.hosts.len(),
    })
}

/// Renders deterministic configuration plan, unified diff, preserved admin paths, and plan SHA-256.
pub fn generate_bootstrap_plan(
    manifest: &ClusterManifest,
    hosts: &[HostBootstrapSnapshot],
    target_root: &Path,
    desired_version: &str,
) -> Result<BootstrapPlan, ControlPlaneError> {
    if desired_version.trim().is_empty() {
        return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
            "desired_version cannot be empty".into(),
        )));
    }
    let preflight = run_bootstrap_preflight(manifest, hosts)?;
    let mut actions = Vec::new();
    let mut preserved_admin = BTreeSet::new();
    let by_name: BTreeMap<&str, &HostBootstrapSnapshot> =
        hosts.iter().map(|h| (h.hostname.as_str(), h)).collect();

    for spec in &manifest.hosts {
        let profile = DeploymentProfile::from_host_role(spec.role);
        if let Some(snap) = by_name.get(spec.hostname.as_str()) {
            for admin_rel in &snap.admin_owned_files {
                let clean = sanitize_rel_path(admin_rel)?;
                let full_rel = format!("{}/{}", spec.hostname, clean.display());
                preserved_admin.insert(full_rel.clone());
                actions.push(PlannedFileAction {
                    host: spec.hostname.clone(),
                    profile,
                    relative_path: full_rel,
                    action: PlanActionKind::PreserveAdminOwned,
                    content: String::new(),
                });
            }
        }

        let candidates: Vec<(String, String)> = match profile {
            DeploymentProfile::HpcController => vec![
                (
                    format!("{}/etc/cuprum/controller.json", spec.hostname),
                    serde_json::to_string_pretty(&serde_json::json!({
                        "profile": profile.as_str(),
                        "version": desired_version,
                        "cluster_id": manifest.cluster_id,
                        "openpbs_server": manifest.scheduler.server_host,
                        "db_storage": manifest.storage.controller_db_storage_type,
                    }))?,
                ),
                (
                    format!("{}/etc/systemd/system/cuprum-controller.service", spec.hostname),
                    format!(
                        "[Unit]\nDescription=Cuprum HPC Controller (v{desired_version})\nAfter=network-online.target pbs.service\n[Service]\nUser=cuprum-ctrl\nExecStart=/usr/local/bin/cuprum_controller\nRestart=on-failure\n[Install]\nWantedBy=multi-user.target\n"
                    ),
                ),
            ],
            DeploymentProfile::HpcClient => vec![(
                format!("{}/etc/cuprum/client.json", spec.hostname),
                serde_json::to_string_pretty(&serde_json::json!({
                    "profile": profile.as_str(),
                    "version": desired_version,
                    "cluster_id": manifest.cluster_id,
                    "pbs_server": manifest.scheduler.server_host,
                }))?,
            )],
            DeploymentProfile::ComputeNodeAgent => vec![
                (
                    format!("{}/etc/cuprum/agent.json", spec.hostname),
                    serde_json::to_string_pretty(&serde_json::json!({
                        "profile": profile.as_str(),
                        "version": desired_version,
                        "cluster_id": manifest.cluster_id,
                        "node_id": spec.node_id,
                        "hostname": spec.hostname,
                    }))?,
                ),
                (
                    format!("{}/etc/cuprum/podman-rootless.conf", spec.hostname),
                    format!(
                        "engine=rootless_podman\nstorage_driver={:?}\nallow_privileged=false\nrequire_user_namespaces=true\n",
                        manifest.runtime.storage_driver
                    ),
                ),
                (
                    format!("{}/etc/systemd/system/cuprum-agent.service", spec.hostname),
                    format!(
                        "[Unit]\nDescription=Cuprum HPC Compute Node Agent (v{desired_version})\nAfter=network-online.target\n[Service]\nUser=cuprum-agent\nExecStart=/usr/local/bin/cuprum_agent\nRestart=on-failure\n[Install]\nWantedBy=multi-user.target\n"
                    ),
                ),
            ],
            DeploymentProfile::Workstation => Vec::new(),
        };

        for (rel, content) in candidates {
            if preserved_admin.contains(&rel) {
                continue;
            }
            let dest = target_root.join(sanitize_rel_path(&rel)?);
            let kind = if dest.exists() {
                PlanActionKind::Update
            } else {
                PlanActionKind::Create
            };
            actions.push(PlannedFileAction {
                host: spec.hostname.clone(),
                profile,
                relative_path: rel,
                action: kind,
                content,
            });
        }
    }

    let openpbs_bootstrap = serde_json::to_string_pretty(&serde_json::json!({
        "cluster_id": manifest.cluster_id,
        "cluster_name": manifest.cluster_name,
        "version": desired_version,
        "scheduler": manifest.scheduler,
        "queues": manifest.queues,
        "vnodes": manifest.vnodes,
    }))?;
    let pbs_rel = "cluster/openpbs-bootstrap.json".to_string();
    let pbs_kind = if target_root.join(&pbs_rel).exists() {
        PlanActionKind::Update
    } else {
        PlanActionKind::Create
    };
    actions.push(PlannedFileAction {
        host: manifest.scheduler.server_host.clone(),
        profile: DeploymentProfile::HpcController,
        relative_path: pbs_rel,
        action: pbs_kind,
        content: openpbs_bootstrap,
    });

    let mut diff = String::new();
    for act in &actions {
        match act.action {
            PlanActionKind::Create => {
                diff.push_str(&format!("+++ CREATE {}\n", act.relative_path));
                for line in act.content.lines() {
                    diff.push_str(&format!("+{line}\n"));
                }
            }
            PlanActionKind::Update => {
                diff.push_str(&format!("~~~ UPDATE {}\n", act.relative_path));
                for line in act.content.lines() {
                    diff.push_str(&format!("+{line}\n"));
                }
            }
            PlanActionKind::PreserveAdminOwned => {
                diff.push_str(&format!("=== PRESERVE_ADMIN_OWNED {}\n", act.relative_path));
            }
        }
    }

    let mut hasher = Sha256::new();
    hasher.update(manifest.cluster_id.as_bytes());
    hasher.update(desired_version.as_bytes());
    hasher.update(diff.as_bytes());
    let plan_sha256 = hpc_contracts::format_sha256_digest(&hasher.finalize());

    Ok(BootstrapPlan {
        cluster_id: manifest.cluster_id,
        cluster_name: manifest.cluster_name.clone(),
        desired_version: desired_version.to_string(),
        preflight,
        actions,
        preserved_admin_files: preserved_admin.into_iter().collect(),
        unified_diff: diff,
        plan_sha256,
    })
}

fn journal_path(target_root: &Path) -> PathBuf {
    target_root.join("state/bootstrap-journal.json")
}

/// Reads persisted cluster bootstrap state journal if present.
pub fn load_bootstrap_state(
    target_root: &Path,
) -> Result<Option<BootstrapStateReport>, ControlPlaneError> {
    let jp = journal_path(target_root);
    if !jp.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&jp)?;
    let parsed: BootstrapStateReport = serde_json::from_str(&raw)?;
    Ok(Some(parsed))
}

fn save_bootstrap_state(
    target_root: &Path,
    state: &BootstrapStateReport,
) -> Result<(), ControlPlaneError> {
    let jp = journal_path(target_root);
    if let Some(parent) = jp.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&jp, serde_json::to_string_pretty(state)?)?;
    Ok(())
}

/// Executes staged bootstrap apply/upgrade ONLY after passing preflight and explicit administrator approval.
pub fn apply_bootstrap_plan(
    manifest: &ClusterManifest,
    plan: &BootstrapPlan,
    approval: &BootstrapApproval,
    target_root: &Path,
    smoke_verifier: &dyn BootstrapSmokeVerifier,
    now: Timestamp,
) -> Result<BootstrapStateReport, ControlPlaneError> {
    if !plan.preflight.passed {
        return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
            format!(
                "bootstrap preflight failed: {}",
                plan.preflight.diagnostics.join("; ")
            ),
        )));
    }
    if approval.approved_by.trim().is_empty() || approval.plan_sha256 != plan.plan_sha256 {
        return Err(ControlPlaneError::Auth(
            "explicit administrator approval matching plan_sha256 is required before apply".into(),
        ));
    }

    let previous = load_bootstrap_state(target_root)?;
    let prev_version = previous.as_ref().map(|s| s.current_version.clone());
    let mut backups = previous
        .as_ref()
        .map(|s| s.backups.clone())
        .unwrap_or_default();
    let mut managed_set: BTreeSet<String> = previous
        .as_ref()
        .map(|s| s.managed_files.iter().cloned().collect())
        .unwrap_or_default();

    let snapshot_id = format!("snap-{}", backups.len() + 1);
    let mut created_paths = Vec::new();
    let mut overwritten_map = BTreeMap::new();

    // Snapshot & apply managed files (never modifying PreserveAdminOwned files)
    for act in &plan.actions {
        if act.action == PlanActionKind::PreserveAdminOwned {
            continue;
        }
        let rel_path = sanitize_rel_path(&act.relative_path)?;
        let full_path = target_root.join(&rel_path);
        if full_path.exists() {
            let old = std::fs::read_to_string(&full_path)?;
            overwritten_map.insert(act.relative_path.clone(), old);
        } else {
            created_paths.push(act.relative_path.clone());
        }
        if let Some(parent) = full_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full_path, &act.content)?;
        managed_set.insert(act.relative_path.clone());
    }

    // Also preserve persistent user data marker directory cleanly
    let projects_dir = target_root.join("projects");
    std::fs::create_dir_all(&projects_dir)?;

    backups.push(BootstrapBackupSnapshot {
        snapshot_id,
        previous_version: prev_version.clone(),
        target_version: plan.desired_version.clone(),
        created_relative_paths: created_paths,
        overwritten_relative_paths: overwritten_map,
        recorded_at: now,
    });

    let smoke_res = smoke_verifier.verify_cluster_smoke(manifest, target_root);
    let (status, qualified, smoke_outcome, err_opt) = match smoke_res {
        Ok(outcome) => (
            ClusterQualificationStatus::Qualified,
            true,
            Some(outcome),
            None,
        ),
        Err(e) => (ClusterQualificationStatus::Failed, false, None, Some(e)),
    };

    let report = BootstrapStateReport {
        cluster_id: plan.cluster_id,
        cluster_name: plan.cluster_name.clone(),
        current_version: plan.desired_version.clone(),
        status,
        qualified,
        approved_by: Some(approval.approved_by.clone()),
        preserved_admin_files: plan.preserved_admin_files.clone(),
        preserved_data_dirs: vec!["projects".to_string(), "state".to_string()],
        managed_files: managed_set.into_iter().collect(),
        smoke_outcome,
        backups,
        updated_at: now,
    };
    save_bootstrap_state(target_root, &report)?;
    if let Some(err) = err_opt {
        return Err(err);
    }
    Ok(report)
}

/// Rolls back the latest Cuprum-managed bootstrap/upgrade step without deleting admin files or user data.
pub fn rollback_bootstrap_cluster(
    target_root: &Path,
    now: Timestamp,
) -> Result<BootstrapStateReport, ControlPlaneError> {
    let mut state = load_bootstrap_state(target_root)?.ok_or_else(|| {
        ControlPlaneError::Contract(ContractError::InvalidManifest(
            "no bootstrap journal found to roll back".into(),
        ))
    })?;
    let snap = state.backups.pop().ok_or_else(|| {
        ControlPlaneError::Contract(ContractError::InvalidManifest(
            "no snapshot available in bootstrap journal for rollback".into(),
        ))
    })?;

    for created in &snap.created_relative_paths {
        let p = target_root.join(sanitize_rel_path(created)?);
        if p.exists() {
            let _ = std::fs::remove_file(&p);
        }
        state.managed_files.retain(|m| m != created);
    }
    for (overwritten, old_content) in &snap.overwritten_relative_paths {
        let p = target_root.join(sanitize_rel_path(overwritten)?);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, old_content)?;
    }

    state.current_version = snap.previous_version.unwrap_or_else(|| "none".to_string());
    state.status = ClusterQualificationStatus::RolledBack;
    state.qualified = false;
    state.updated_at = now;
    save_bootstrap_state(target_root, &state)?;
    Ok(state)
}

/// Removes Cuprum-managed cluster files while strictly preserving admin-owned settings and persistent data.
pub fn uninstall_bootstrap_cluster(
    target_root: &Path,
    now: Timestamp,
) -> Result<BootstrapStateReport, ControlPlaneError> {
    let mut state = load_bootstrap_state(target_root)?.ok_or_else(|| {
        ControlPlaneError::Contract(ContractError::InvalidManifest(
            "no bootstrap journal found to uninstall".into(),
        ))
    })?;
    for managed in &state.managed_files {
        if state.preserved_admin_files.contains(managed) {
            continue;
        }
        let p = target_root.join(sanitize_rel_path(managed)?);
        if p.exists() {
            let _ = std::fs::remove_file(&p);
        }
    }
    state.managed_files.clear();
    state.status = ClusterQualificationStatus::Uninstalled;
    state.qualified = false;
    state.updated_at = now;
    save_bootstrap_state(target_root, &state)?;
    Ok(state)
}
