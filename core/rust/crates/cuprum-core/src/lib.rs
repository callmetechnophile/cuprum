//! Authoritative Cuprum core engine composing registry, policy, execution, storage, Drive, and scheduling.

#[cfg(not(target_os = "linux"))]
compile_error!(
    "Cuprum builds exclusively for Linux systems (including Linux/WSL2 hosted on Windows)."
);

pub mod account_integrations;
pub mod admin_config;
pub mod agent_gateway;
pub mod backup;
pub mod config;
pub mod cuda_compute;
pub mod device_registry;
pub mod drive;
pub mod external_adapter;
pub mod graph_context;
pub mod installer;
pub mod migrations;
pub mod mutation_policy;
pub mod pkg_adapter;
pub mod projects;
pub mod provision;
pub mod resource_env;
pub mod rocm_compute;
pub mod sessions;
pub mod ssh_identity;

pub use account_integrations::{
    add_connected_account, disconnect_connected_account, execute_github_publish,
    generate_pkce_challenge, get_connected_account, list_connected_accounts,
    reauthenticate_or_replace_credential, select_default_connected_account, sync_accounts_to_graph,
    validate_account_for_operation, AccountIntegrationError, AuthFlowKind, ConnectAccountInput,
    ConnectedAccountRecord, GitHubPublishOutcome, GitHubPublishPreflight, GitHubPublishRequest,
    IntegrationCategory, IntegrationProvider, PkceChallengeBundle,
};
pub use admin_config::{
    build_drive_sync_payload, check_username_uniqueness, decrypt_admin_google_credentials,
    delete_admin_profile, detect_verified_logo_format, load_admin_config, parse_drive_folder_url,
    redact_admin_config_for_display, reencrypt_admin_credentials, repair_admin_config_from_backup,
    save_admin_config, save_sanitized_profile_logo, validate_admin_config, validate_date_of_birth,
    validate_email, validate_full_name, validate_google_api_key, validate_oauth_client_id,
    validate_picker_project_number, validate_username, AdminAppearance, AdminApplicationMeta,
    AdminAuthentication, AdminConfig, AdminConfigError, AdminDriveFolder, AdminDrivePermissions,
    AdminGoogleConfig, AdminProfile, AdminRegistrationMeta, AdminStoragePaths, AdminStorageSection,
    LogoImageFormat, StoredLogoResult, ADMIN_SCHEMA_VERSION, DOB_PRIVACY_EXPLANATION,
    MAX_LOGO_UPLOAD_BYTES,
};
pub use agent_gateway::{
    add_agent_credential, cancel_agent_session, create_agent_session,
    get_effective_agent_preference, invoke_agent_session, list_agent_credentials,
    list_agent_provenance, mask_secret_preview, revoke_agent_credential, rotate_agent_credential,
    set_agent_preference, validate_agent_credential, AgentAdapterOutput, AgentContextRequest,
    AgentContextSnippet, AgentCredentialMetadata, AgentGatewayError, AgentInvocationResult,
    AgentPreferenceRecord, AgentProvenanceEntry, AgentProviderAdapter, AgentSessionRecord,
    AgentToolOutcome, CancellationHandle, InvokeAgentSessionInput, MockBehavior,
    MockProviderAdapter, ModelCapabilities, OpenAiCompatibleAdapter, ProviderKind,
    SetAgentPreferenceInput, TokenCostUsage, TypedAgentToolCall,
};
pub use backup::{
    compute_sha256_bytes, compute_sha256_file, create_session_backup, list_backups,
    restore_session_backup, BackupError, BackupRecord, RestoreOutcome, SessionBackupManifest,
};
pub use config::{ConfigError, WorkspaceLayoutConfig};
pub use cuda_compute::{
    plan_cuda_compute, ContainerGpuTransport, CudaCheckState, CudaComputeError, CudaComputePlan,
    CudaDecisionStates, CudaExecutionProvenance, CudaProbeSnapshot, CudaWorkloadRequirement,
    ExecutionBackendSelection,
};
pub use device_registry::{
    format_human_config, list_visible_devices, prune_stale_devices, sync_devices_to_graph,
    upsert_connected_device, ConnectedDeviceRecord, CpuProbe, DeviceOrigin, DeviceProbeSource,
    DeviceRegistryError, GpuProbe, LinuxHostProbeSource, LocalSystemConfigReport,
    NetworkInterfaceProbe, OsProbe, ProbeField, ProbeStatus, RamProbe, RuntimeProbe,
    StorageDeviceProbe, DEVICE_INVENTORY_SCHEMA_VERSION,
};
pub use drive::{
    current_rust_os_user_id, ensure_no_secret_fields, DriveAccountStatus, DriveConflictRecord,
    DriveControlError, DriveControlStore, DriveFolderBinding, DriveSyncAuditRecord,
    DriveSyncCheckpointRecord, DriveSyncEntryRecord, DriveSyncStatusReport, IncomingConflictInput,
};
pub use external_adapter::{
    invoke_with_rust_retry_policy, is_permitted_external_operation, validate_adapter_response,
    ExternalAdapterBridge, ExternalAdapterError, ExternalAdapterRequest, ExternalAdapterResponse,
    SubprocessPythonAdapter, ADAPTER_PROTOCOL_VERSION,
};
pub use graph_context::{
    ConflictOutcome, FactKind, GraphContextBackend, GraphContextError, GraphContextStatus,
    GraphEdgeRecord, GraphEntityKind, GraphExportBundle, GraphNodeRecord, GraphReconcileReport,
    GraphTraversalResult, SqliteGraphContextStore, UpsertGraphEdgeInput, UpsertGraphNodeInput,
    GRAPH_SCHEMA_VERSION,
};
pub use hpc_contracts::{
    AllocationSpec, HpcJobSubmissionSpec, MeasuredQuantity, MeasuredResourceVector,
    ResourceQuality, ResourceVector, ResourceView, RootlessPodmanJobPolicy, SchedulerAdapter,
    SchedulerCapabilities, SchedulerJobId, SchedulerJobRecord,
};
pub use installer::{
    ensure_tool_installed, ensure_tool_installed_for_arch, get_tool_installation,
    inspect_tool_readiness, inspect_tool_readiness_for_arch, record_container_image,
    save_tool_installation, InstallError, ToolEnsureOutcome, ToolInstallationRecord,
};
pub use migrations::{
    apply_migrations, backup_sqlite_before_migration, migrate_legacy_installed_tools_from_registry,
    MigrationError, MigrationReport, CURRENT_SCHEMA_VERSION,
};
pub use mutation_policy::{
    activate_mutation_mode, bump_project_policy_version, declared_tool_capabilities,
    evaluate_and_record_mutation, grant_mutation_approval, grant_project_capability,
    inspect_mutation_status, list_grants_for_principal, list_mutation_audit_events,
    revoke_project_grant, set_mutation_mode_safeguard, ActionRiskLevel, EvaluateMutationInput,
    GrantApprovalInput, GrantMutationInput, MutationAuditRecord, MutationDecisionOutcome,
    MutationGrantRecord, MutationMode, MutationPolicyError, MutationPolicyStatus,
    ToolCapabilityDeclaration,
};
pub use pkg_adapter::{
    host_prerequisite_packages, parse_package_version_output, select_adapter_for_platform,
    select_adapters_for_platform, ApkAdapter, AptAdapter, DnfAdapter, EmergeAdapter,
    PackageActionPlan, PackageActionResult, PackageManagerAdapter, PackageManagerError,
    PacmanAdapter, XbpsAdapter,
};
pub use projects::{
    associate_project_tool, create_project, create_project_for_actor, delete_project_staged,
    get_active_project_for_actor, get_project, get_project_for_actor, grant_project_membership,
    list_projects, list_projects_for_actor, open_project_for_actor, register_project_resource,
    validate_project_name, ProjectDeletionOutcome, ProjectError, ProjectLifecycleState,
    ProjectRecord, ProjectRole,
};
pub use provision::{
    check_rootless_podman_health, check_rootless_podman_health_cached,
    inspect_linux_provision_status, inspect_provision_status, install_missing_debian_packages,
    install_missing_host_prerequisites, validate_rootfs_archive_for_wsl, DebianProvisionStatus,
    LinuxProvisionStatus, ProvisionError, RootlessPodmanHealth,
};
pub use resource_env::{
    cleanup_project_environment, get_project_environment, list_resource_audit_events,
    measured_vector_from_allocation, open_project_environment, preflight_environment_resources,
    reconcile_orphaned_environments, record_environment_telemetry, request_allocation_resize,
    unknown_measured_vector, EnvironmentPreflightReport, EnvironmentRuntimeKind,
    HostCapacitySnapshot, OpenProjectEnvInput, ProjectEnvironmentRecord, ProjectResourceQuota,
    ResizeGuidanceReport, ResourceAuditEventRecord, ResourceEnvError, ToolResourceRequirements,
    DEFAULT_MAX_TELEMETRY_AGE_SECS,
};
pub use rocm_compute::{
    plan_rocm_compute, ContainerRocmTransport, RocmCheckState, RocmComputeError, RocmComputePlan,
    RocmDecisionStates, RocmProbeSnapshot, RocmWorkloadRequirement,
};
pub use sessions::{
    ensure_observability_tables, get_job_metrics, get_provenance as get_sqlite_provenance,
    get_session, list_job_logs, list_job_traces, list_session_events, mark_session_clean_shutdown,
    record_activity_event, record_execution_log, record_execution_metrics, record_execution_trace,
    save_provenance as save_sqlite_provenance, summarize_and_prune_observability,
    ActivityEventRecord, PersistentExecutionLog, PersistentExecutionProvenance,
    PersistentTraceRecord, SessionError, SessionRecord,
};
pub use ssh_identity::{
    cleanup_expired_ssh_sessions, get_ssh_session, list_ssh_audit_events, open_ssh_session,
    register_cuprum_identity, register_ssh_host_profile, revoke_cuprum_identity,
    set_ssh_user_mapping, transition_ssh_session, validate_safe_remote_workdir,
    validate_safe_ssh_token, CuprumIdentityRecord, OpenSshSessionInput, SshAuditEventRecord,
    SshCredentialMode, SshHostProfileRecord, SshIdentityError, SshRemoteSessionRecord,
    SshUserMappingInput, SshUserMappingRecord, REMOTE_SSH_PROTOCOL_VERSION, SSH_CONNECTIVITY_MODE,
};

use colab_manager::ColabCapabilities;
use container_manager::{ContainerError, ContainerManager, ProcessExecutionResult, ResourceLimits};
use environment_engine::{
    discover_architecture_report, discover_host_and_env, discover_host_diagnostics,
    discover_local_environment, discover_workspace_info, ArchitectureReport, CuprumWorkspaceInfo,
    HostDiagnosticsReport, LocalEnvironmentSnapshot, WorkspaceError,
};
use execution_policy::{
    enforce_confirmation, evaluate_routing, ColabCapabilityInput, ExecutionConfirmation,
    ExecutionEnvironment, PolicyError, RoutingDecision,
};
use registry_engine::{
    CategoryRecord, MissingMetadataReport, RegistryError, RegistryStore, ToolRecord,
};
use resolver_engine::{
    normalize_pod_image_name, resolve_dependencies, resolve_pod_dependencies, PodResolutionPlan,
    ResolutionPlan, ResolverError,
};
pub use resolver_engine::{ConflictFinding as PodConflictFinding, PodResolutionPlan as PodPlan};
use result_manager::ExecutionProvenance;
pub use scheduler_engine::{
    validate_hybrid_workflow, HybridWorkflowGraph, JobResourceRequest, JobState, JobSubmission,
    QueueStatusSummary, ResourceCapacity, ScheduledJob, SchedulerEngine, SchedulerError,
};
use security_manager::{MasterKeyStore, SecurityError};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use storage_manager::{
    CleanupOutcome, CleanupPreview, StorageBudgetReport, StorageError, StorageManager, StorageUsage,
};
pub use telemetry_engine::{ExecutionMetricsSample, ExecutionStage, ObservabilitySummary};
use telemetry_engine::{TelemetryLevel, TelemetryLog};

pub use storage_manager::{
    CleanupBucketPlan as CoreCleanupBucketPlan, CleanupOutcome as CoreCleanupOutcome,
    CleanupPreview as CoreCleanupPreview,
};

fn dir_bytes_bounded(path: &Path, max_entries: usize) -> u64 {
    if !path.exists() {
        return 0;
    }
    let mut stack = vec![path.to_path_buf()];
    let mut total = 0u64;
    let mut visited = 0usize;
    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > max_entries {
                return total;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() && !meta.file_type().is_symlink() {
                stack.push(entry.path());
            }
        }
    }
    total
}

fn find_wsl_vhdx_bytes(layout: &WorkspaceLayoutConfig) -> u64 {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(wsl) = &layout.wsl_storage_root {
        roots.push(wsl.clone());
    }
    roots.push(PathBuf::from("/mnt/d/Electronics/wsl"));
    let mut total = 0u64;
    for root in roots {
        if !root.exists() {
            continue;
        }
        let candidate = root.join("ext4.vhdx");
        if candidate.is_file() {
            if let Ok(m) = std::fs::metadata(&candidate) {
                total = total.saturating_add(m.len());
            }
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(&root) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    let sub = p.join("ext4.vhdx");
                    if sub.is_file() {
                        if let Ok(m) = std::fs::metadata(&sub) {
                            total = total.saturating_add(m.len());
                        }
                    }
                    let local_state = p.join("LocalState").join("ext4.vhdx");
                    if local_state.is_file() {
                        if let Ok(m) = std::fs::metadata(&local_state) {
                            total = total.saturating_add(m.len());
                        }
                    }
                }
            }
        }
    }
    total
}

pub fn measure_startup_storage_usage(
    layout: &WorkspaceLayoutConfig,
    state_conn: &rusqlite::Connection,
) -> StorageUsage {
    let reserved_staging: u64 = state_conn
        .query_row(
            "SELECT COALESCE(SUM(bytes), 0) FROM storage_reservations WHERE bucket = 'simulation_temp'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as u64;
    let reserved_colab: u64 = state_conn
        .query_row(
            "SELECT COALESCE(SUM(bytes), 0) FROM storage_reservations WHERE bucket = 'colab_staging'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as u64;

    StorageUsage {
        colab_staging_bytes: reserved_colab,
        staging_bytes: reserved_staging,
        wsl_vhdx_bytes: find_wsl_vhdx_bytes(layout),
        ..StorageUsage::default()
    }
}

pub fn measure_workspace_storage_usage(
    layout: &WorkspaceLayoutConfig,
    state_conn: &rusqlite::Connection,
) -> StorageUsage {
    let reserved_staging: u64 = state_conn
        .query_row(
            "SELECT COALESCE(SUM(bytes), 0) FROM storage_reservations WHERE bucket = 'simulation_temp'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as u64;
    let reserved_colab: u64 = state_conn
        .query_row(
            "SELECT COALESCE(SUM(bytes), 0) FROM storage_reservations WHERE bucket = 'colab_staging'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as u64;

    StorageUsage {
        podman_cache_bytes: dir_bytes_bounded(&layout.containers_root, 20_000),
        apt_cache_bytes: dir_bytes_bounded(&layout.cache_root.join("apt"), 10_000),
        git_build_cache_bytes: dir_bytes_bounded(&layout.cache_root.join("git"), 15_000)
            .saturating_add(dir_bytes_bounded(
                &layout.cache_root.join("rust-target-linux"),
                15_000,
            )),
        package_cache_bytes: dir_bytes_bounded(&layout.cache_root.join("pip"), 15_000)
            .saturating_add(dir_bytes_bounded(&layout.cache_root.join("uv"), 15_000)),
        colab_staging_bytes: dir_bytes_bounded(&layout.cache_root.join("colab"), 5_000)
            .saturating_add(reserved_colab),
        staging_bytes: dir_bytes_bounded(&layout.cache_root.join("tmp"), 10_000)
            .saturating_add(reserved_staging),
        installer_staging_bytes: dir_bytes_bounded(&layout.cache_root.join("downloads"), 5_000),
        wsl_vhdx_bytes: find_wsl_vhdx_bytes(layout),
        user_projects_bytes: dir_bytes_bounded(&layout.projects_root, 20_000),
        simulation_results_bytes: dir_bytes_bounded(&layout.results_root, 20_000),
    }
}

pub fn telemetry_opt_in_enabled(conn: &rusqlite::Connection) -> bool {
    if let Ok(val) = std::env::var("CUPRUM_TELEMETRY_OPT_IN") {
        let low = val.trim().to_ascii_lowercase();
        if matches!(low.as_str(), "1" | "true" | "yes") {
            return true;
        }
        if matches!(low.as_str(), "0" | "false" | "no") {
            return false;
        }
    }
    conn.query_row(
        "SELECT value_json FROM system_config WHERE key = 'telemetry_opt_in'",
        [],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| serde_json::from_str::<bool>(&s).ok())
    .unwrap_or(false)
}
use thiserror::Error;
pub use tool_library::{
    build_startup_update_report, defer_tool_update, ensure_library_schema, execute_tool_update,
    execute_update_all, ignore_tool_version, inspect_single_tool_update, inspect_tool_status,
    install_tool_on_demand, install_tool_with_options, list_available_updates,
    list_installed_tools, list_update_history, CatalogError, CatalogToolRecord, CategoryEntry,
    HostTargetSpec, InstallAction, InstallationError, InstalledToolRow, LibraryRegistryError,
    LiveContainerProvisioner, StartupUpdateReport, ToolCatalog, ToolEditionOption, ToolInspection,
    ToolStatusSummary, ToolUpdateHistoryRow, UpdateCandidate, UpdateError, UpdateExecutionReport,
    UpdatePlan,
};
pub use transfer_manager::{TransferError, TransferItem, TransferManifest};
use uuid::Uuid;
pub use version_discovery_engine::{
    evaluate_schedule, get_version_state, run_discovery_cycle, CheckOptions, DiscoveryCycleReport,
    LiveUpstreamTransport, ScheduleStatus, SchedulerError as DiscoverySchedulerError,
    UpstreamTransport, DEFAULT_DISCOVERY_INTERVAL_HOURS,
};
use workload_analyzer::{analyze_footprint, SimulationFootprint, WorkloadMetadata};

#[derive(Debug, Error)]
pub enum CoreError {
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error(transparent)]
    Resolver(#[from] ResolverError),
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Policy(#[from] PolicyError),
    #[error(transparent)]
    Scheduler(#[from] SchedulerError),
    #[error(transparent)]
    Security(#[from] SecurityError),
    #[error(transparent)]
    Drive(#[from] DriveControlError),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Migration(#[from] MigrationError),
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error(transparent)]
    Install(#[from] InstallError),
    #[error(transparent)]
    Backup(#[from] BackupError),
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error(transparent)]
    MutationPolicy(#[from] MutationPolicyError),
    #[error(transparent)]
    GraphContext(#[from] GraphContextError),
    #[error(transparent)]
    AgentGateway(#[from] AgentGatewayError),
    #[error(transparent)]
    DeviceRegistry(#[from] DeviceRegistryError),
    #[error(transparent)]
    AccountIntegration(#[from] AccountIntegrationError),
    #[error(transparent)]
    SshIdentity(#[from] SshIdentityError),
    #[error(transparent)]
    ResourceEnv(#[from] ResourceEnvError),
    #[error(transparent)]
    CudaCompute(#[from] CudaComputeError),
    #[error("{0}")]
    RocmCompute(#[from] RocmComputeError),
    #[error(transparent)]
    Provision(#[from] ProvisionError),
    #[error(transparent)]
    ExternalAdapter(#[from] ExternalAdapterError),
    #[error(transparent)]
    Workspace(#[from] WorkspaceError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Discovery(#[from] DiscoverySchedulerError),
    #[error(transparent)]
    LibraryInstall(#[from] InstallationError),
    #[error(transparent)]
    LibraryUpdate(#[from] UpdateError),
    #[error(transparent)]
    LibraryRegistry(#[from] LibraryRegistryError),
    #[error(transparent)]
    AdminConfig(#[from] AdminConfigError),
    #[error("no pending routing decision found for job `{0}`")]
    PendingDecisionNotFound(Uuid),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkloadAnalysisOutcome {
    pub footprint: SimulationFootprint,
    pub routing: RoutingDecision,
    pub resolution: ResolutionPlan,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightCheckItem {
    pub name: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightReport {
    pub target: String,
    pub overall_status: String,
    pub pod_resolution: Option<PodResolutionPlan>,
    pub podman_health: RootlessPodmanHealth,
    pub checks: Vec<PreflightCheckItem>,
}

pub fn summarize_check_statuses(checks: &[PreflightCheckItem]) -> String {
    if checks.iter().any(|c| c.status == "FAIL") {
        "FAIL".to_string()
    } else if checks
        .iter()
        .any(|c| c.status == "WARNING" || c.status == "UNVERIFIED")
    {
        "WARNING".to_string()
    } else {
        "PASS".to_string()
    }
}

pub type PreparedQueuedPodmanJob = (
    ToolRecord,
    container_manager::ContainerInvocationPlan,
    ExecutionEnvironment,
    String,
    Vec<String>,
    bool,
    Duration,
);

pub struct CuprumEngine {
    pub registry: RegistryStore,
    pub storage: StorageManager,
    pub containers: ContainerManager,
    pub scheduler: SchedulerEngine,
    pub telemetry: TelemetryLog,
    pub drive_store: DriveControlStore,
    pub state_conn: rusqlite::Connection,
    pub state_db_path: Option<PathBuf>,
    pub layout: WorkspaceLayoutConfig,
    pub active_session: SessionRecord,
    pub migration_report: MigrationReport,
    pub repo_root: PathBuf,
    pub active_pids: HashMap<Uuid, u32>,
    shared_active_pids: std::sync::Arc<std::sync::Mutex<HashMap<Uuid, u32>>>,
    shared_active_containers: std::sync::Arc<std::sync::Mutex<HashMap<Uuid, String>>>,
    shared_cancelled_jobs: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<Uuid>>>,
    pending_decisions: HashMap<Uuid, (String, RoutingDecision)>,
    provenance_records: HashMap<Uuid, ExecutionProvenance>,
    colab_caps: ColabCapabilities,
    pub tool_catalog: Option<ToolCatalog>,
    pub admin_paths: AdminStoragePaths,
    pub key_store: MasterKeyStore,
    cached_host_diagnostics: std::sync::Mutex<Option<HostDiagnosticsReport>>,
    cached_arch_report: std::sync::Mutex<Option<ArchitectureReport>>,
}

impl CuprumEngine {
    pub fn open(
        manifest_path: &Path,
        sqlite_db_path: Option<&Path>,
        initial_storage: StorageUsage,
    ) -> Result<Self, CoreError> {
        if let Some(p) = sqlite_db_path {
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
        }
        let registry = RegistryStore::from_json_file(manifest_path, sqlite_db_path)?;
        let jobs_db_path = sqlite_db_path.map(|p| p.with_file_name("cuprum_jobs.sqlite"));
        let drive_db_path = sqlite_db_path.map(|p| p.with_file_name("cuprum_drive.sqlite"));
        let state_db_path = sqlite_db_path.map(|p| p.with_file_name("cuprum_state.sqlite"));
        let mut scheduler = SchedulerEngine::open(jobs_db_path.as_deref())?;
        let drive_store = DriveControlStore::open(drive_db_path.as_deref())?;
        let state_conn = match &state_db_path {
            Some(p) => {
                if let Some(parent) = p.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                rusqlite::Connection::open(p)?
            }
            None => rusqlite::Connection::open_in_memory()?,
        };
        let default_layout = WorkspaceLayoutConfig::discover_default();
        let backup_dir_for_migration = state_db_path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.join("backups")));
        let migration_report = apply_migrations(
            &state_conn,
            state_db_path.as_deref(),
            backup_dir_for_migration.as_deref(),
        )?;
        sessions::ensure_observability_tables(&state_conn)?;
        let _migrated_legacy_tools =
            migrate_legacy_installed_tools_from_registry(&state_conn, &registry)?;
        let mut layout = match WorkspaceLayoutConfig::load_from_sqlite(&state_conn)? {
            Some(saved) => saved,
            None => {
                default_layout.save_to_sqlite(&state_conn)?;
                default_layout.clone()
            }
        };
        if std::env::var_os("CUPRUM_WORKSPACE_ROOT").is_some_and(|v| !v.is_empty()) {
            layout = default_layout.clone();
            let _ = layout.save_to_sqlite(&state_conn);
        }
        let env_snap = discover_local_environment();
        let os_release_label: String = if cfg!(unix) {
            let p = environment_engine::discover_linux_platform(
                None,
                env_snap.gpu.is_some(),
                false,
                false,
                &[],
            );
            p.os_release.pretty_name
        } else {
            env_snap
                .debian_release
                .clone()
                .unwrap_or_else(|| format!("windows-host ({})", std::env::consts::ARCH))
        };
        let active_session = sessions::start_session_with_os_release(
            &state_conn,
            Some(os_release_label.as_str()),
            env_snap.debian_release.as_deref(),
            None,
        )?;
        let recovered = scheduler.recover_interrupted_jobs()?;

        let manifest_ancestor = manifest_path
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .filter(|p| {
                !p.as_os_str().is_empty() && p.join("adapters").join("external_adapter.py").exists()
            })
            .map(Path::to_path_buf);

        let repo_root = std::env::var_os("CUPRUM_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.join("adapters").join("external_adapter.py").exists())
            .or(manifest_ancestor)
            .or_else(|| {
                discover_workspace_info(None, None, false)
                    .ok()
                    .map(|w| w.root)
            })
            .unwrap_or_else(|| {
                manifest_path
                    .parent()
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
            });

        let _ = record_activity_event(
            &state_conn,
            &active_session.session_id,
            "info",
            "cuprum-core",
            "session_started",
            "Initialized Cuprum core engine and active session",
            &serde_json::json!({
                "categories": registry.registry().categories.len(),
                "tools": registry.sqlite_tool_count()?,
                "recovered_interrupted_jobs": recovered.len(),
                "schema_version": migration_report.current_version,
            }),
        );

        let mut telemetry = TelemetryLog::new();
        telemetry.record(
            TelemetryLevel::Info,
            "cuprum-core",
            "Initialized Cuprum core engine",
            serde_json::json!({
                "categories": registry.registry().categories.len(),
                "tools": registry.sqlite_tool_count()?,
                "recovered_interrupted_jobs": recovered.len(),
                "session_id": active_session.session_id,
            }),
        );
        let effective_storage = if initial_storage.logical_cache_bytes() == 0
            && initial_storage.user_projects_bytes == 0
            && initial_storage.simulation_results_bytes == 0
        {
            let mut measured = measure_startup_storage_usage(&layout, &state_conn);
            if initial_storage.wsl_vhdx_bytes > 0 {
                measured.wsl_vhdx_bytes = initial_storage.wsl_vhdx_bytes;
            }
            measured
        } else {
            initial_storage
        };
        let tool_catalog = ToolCatalog::load_from_repo_root(&repo_root)
            .ok()
            .or_else(|| ToolCatalog::load_from_repo_root(&layout.workspace_root).ok());
        Ok(Self {
            registry,
            storage: StorageManager::new(effective_storage),
            containers: ContainerManager::new(),
            scheduler,
            telemetry,
            drive_store,
            state_conn,
            state_db_path,
            layout,
            active_session,
            migration_report,
            repo_root,
            active_pids: HashMap::new(),
            shared_active_pids: std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())),
            shared_active_containers: std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())),
            shared_cancelled_jobs: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashSet::new(),
            )),
            pending_decisions: HashMap::new(),
            provenance_records: HashMap::new(),
            colab_caps: ColabCapabilities::default(),
            tool_catalog,
            admin_paths: AdminStoragePaths::discover_default(),
            key_store: MasterKeyStore::open_default(),
            cached_host_diagnostics: std::sync::Mutex::new(None),
            cached_arch_report: std::sync::Mutex::new(None),
        })
    }

    pub fn set_admin_storage(&mut self, paths: AdminStoragePaths, key_store: MasterKeyStore) {
        self.admin_paths = paths;
        self.key_store = key_store;
    }

    pub fn registration_status(&self) -> serde_json::Value {
        let local_path = self.admin_paths.config_path.display().to_string();
        let backend_kind = self.key_store.backend_kind();
        let active_key_ref = self.key_store.active_key_reference().ok().flatten();
        match load_admin_config(&self.admin_paths) {
            Ok(cfg) => serde_json::json!({
                "registered": cfg.registration.completed,
                "needs_repair": false,
                "local_config_path": local_path,
                "backup_exists": self.admin_paths.backup_path.exists(),
                "key_backend": backend_kind,
                "active_key_reference": active_key_ref,
                "profile": redact_admin_config_for_display(&cfg),
            }),
            Err(AdminConfigError::NotRegistered) => serde_json::json!({
                "registered": false,
                "needs_repair": self.admin_paths.backup_path.exists(),
                "local_config_path": local_path,
                "backup_exists": self.admin_paths.backup_path.exists(),
                "key_backend": backend_kind,
                "active_key_reference": active_key_ref,
            }),
            Err(err) => serde_json::json!({
                "registered": false,
                "needs_repair": true,
                "corrupt_error": security_manager::redact_secrets(&err.to_string()),
                "local_config_path": local_path,
                "backup_exists": self.admin_paths.backup_path.exists(),
                "key_backend": backend_kind,
                "active_key_reference": active_key_ref,
            }),
        }
    }

    pub fn save_admin_registration(&mut self, cfg: AdminConfig) -> Result<String, CoreError> {
        let os_uid = self.key_store.os_user_id().to_string();
        let sha = save_admin_config(
            &self.admin_paths,
            &cfg,
            Some(&self.state_conn),
            Some(&os_uid),
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "cuprum-core",
            "admin_registration_saved",
            &format!("Saved admin.json for username `{}`", cfg.profile.username),
            &serde_json::json!({
                "user_id": cfg.profile.user_id,
                "sync_status": cfg.storage.sync_status,
                "drive_folder_id": cfg.google.drive_folder.folder_id,
                "config_sha256": sha,
            }),
        );
        Ok(sha)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn edit_admin_profile(
        &mut self,
        full_name: Option<String>,
        username: Option<String>,
        email: Option<String>,
        date_of_birth: Option<Option<String>>,
        appearance: Option<AdminAppearance>,
        sync_dob: Option<bool>,
        sync_logo: Option<bool>,
        drive_sync: Option<bool>,
    ) -> Result<AdminConfig, CoreError> {
        let mut cfg = load_admin_config(&self.admin_paths)?;
        if let Some(name) = full_name {
            cfg.profile.full_name = validate_full_name(&name)?;
        }
        if let Some(uname) = username {
            let valid = validate_username(&uname)?;
            check_username_uniqueness(
                &self.state_conn,
                self.key_store.os_user_id(),
                &valid,
                Some(&cfg.profile.user_id),
            )?;
            cfg.profile.username = valid;
        }
        if let Some(new_email) = email {
            let valid_email = validate_email(&new_email)?;
            if !valid_email.eq_ignore_ascii_case(&cfg.profile.email) {
                cfg.authentication.authentication_status = "reverification_required".to_string();
            }
            cfg.profile.email = valid_email;
        }
        if let Some(dob_opt) = date_of_birth {
            cfg.profile.date_of_birth = match dob_opt {
                Some(ref raw) if !raw.trim().is_empty() => Some(validate_date_of_birth(raw)?),
                _ => None,
            };
        }
        if let Some(app) = appearance {
            cfg.appearance = Some(app);
        }
        if let Some(v) = sync_dob {
            cfg.storage.synchronize_date_of_birth = v;
        }
        if let Some(v) = sync_logo {
            cfg.storage.synchronize_profile_logo = v;
        }
        if let Some(v) = drive_sync {
            cfg.storage.drive_synchronization = v;
        }
        cfg.registration.last_updated = jiff::Timestamp::now().to_string();
        self.save_admin_registration(cfg.clone())?;
        Ok(cfg)
    }

    pub fn update_admin_profile_logo(
        &mut self,
        raw_bytes: &[u8],
    ) -> Result<AdminConfig, CoreError> {
        let mut cfg = load_admin_config(&self.admin_paths)?;
        let stored = save_sanitized_profile_logo(&self.admin_paths, raw_bytes)?;
        cfg.profile.profile_logo = Some(stored.relative_path);
        cfg.registration.last_updated = jiff::Timestamp::now().to_string();
        self.save_admin_registration(cfg.clone())?;
        Ok(cfg)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_admin_google_credentials(
        &mut self,
        oauth_client_id: Option<&str>,
        picker_project_number: Option<Option<&str>>,
        drive_api_enabled: Option<bool>,
        picker_api_enabled: Option<bool>,
        picker_api_key: Option<&str>,
        google_api_key: Option<&str>,
    ) -> Result<AdminConfig, CoreError> {
        let mut cfg = load_admin_config(&self.admin_paths)?;
        if let Some(cid) = oauth_client_id {
            cfg.google.oauth_client_id = validate_oauth_client_id(cid)?;
        }
        if let Some(pn_opt) = picker_project_number {
            cfg.google.picker_project_number = match pn_opt {
                Some(raw) if !raw.trim().is_empty() => Some(validate_picker_project_number(raw)?),
                _ => None,
            };
        }
        if let Some(v) = drive_api_enabled {
            cfg.google.drive_api_enabled = v;
        }
        if let Some(v) = picker_api_enabled {
            cfg.google.picker_api_enabled = v;
        }
        if let Some(raw_pk) = picker_api_key {
            let trimmed = validate_google_api_key(raw_pk, "picker_api_key")?;
            let enc = self
                .key_store
                .encrypt_field("picker_api_key", trimmed.as_bytes())
                .map_err(AdminConfigError::from)?;
            cfg.google.picker_api_key_reference = enc.key_reference.clone();
            cfg.google.encrypted_picker_api_key = Some(enc);
        }
        if let Some(raw_gk) = google_api_key {
            let trimmed = validate_google_api_key(raw_gk, "google_api_key")?;
            let enc = self
                .key_store
                .encrypt_field("google_api_key", trimmed.as_bytes())
                .map_err(AdminConfigError::from)?;
            cfg.google.encrypted_google_api_key = Some(enc);
        }
        cfg.registration.last_updated = jiff::Timestamp::now().to_string();
        self.save_admin_registration(cfg.clone())?;
        Ok(cfg)
    }

    pub fn update_admin_drive_folder(
        &mut self,
        folder_id: &str,
        folder_name: &str,
        folder_url: &str,
        permissions: Option<AdminDrivePermissions>,
    ) -> Result<AdminConfig, CoreError> {
        let mut cfg = load_admin_config(&self.admin_paths)?;
        let (parsed_id, canonical_url) = parse_drive_folder_url(folder_url)?;
        if parsed_id != folder_id {
            return Err(CoreError::AdminConfig(AdminConfigError::Validation {
                field: "folder_id".to_string(),
                message: "folder_id does not match extracted URL folder ID".to_string(),
            }));
        }
        cfg.google.drive_folder = AdminDriveFolder {
            folder_id: parsed_id,
            folder_name: folder_name.trim().to_string(),
            folder_url: canonical_url,
            permissions,
        };
        cfg.storage.drive_file_id = None;
        cfg.storage.sync_status = "pending".to_string();
        cfg.registration.last_updated = jiff::Timestamp::now().to_string();
        self.save_admin_registration(cfg.clone())?;
        Ok(cfg)
    }

    pub fn mark_admin_sync_result(
        &mut self,
        sync_status: &str,
        drive_file_id: Option<&str>,
        drive_file_sha256: Option<&str>,
        error_msg: Option<&str>,
    ) -> Result<AdminConfig, CoreError> {
        let mut cfg = load_admin_config(&self.admin_paths)?;
        cfg.storage.sync_status = sync_status.to_string();
        if let Some(fid) = drive_file_id {
            cfg.storage.drive_file_id = Some(fid.to_string());
        }
        if let Some(sha) = drive_file_sha256 {
            cfg.storage.drive_file_sha256 = Some(sha.to_string());
        }
        if sync_status == "synced" {
            cfg.storage.last_sync_at = Some(jiff::Timestamp::now().to_string());
            cfg.storage.last_sync_error = None;
        } else {
            cfg.storage.last_sync_error = error_msg.map(security_manager::redact_secrets);
        }
        cfg.registration.last_updated = jiff::Timestamp::now().to_string();
        self.save_admin_registration(cfg.clone())?;
        Ok(cfg)
    }

    pub fn repair_admin_registration(&mut self) -> Result<AdminConfig, CoreError> {
        let os_uid = self.key_store.os_user_id().to_string();
        let cfg = repair_admin_config_from_backup(
            &self.admin_paths,
            Some(&self.state_conn),
            Some(&os_uid),
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "warn",
            "cuprum-core",
            "admin_registration_repaired",
            "Repaired admin.json from verified backup",
            &serde_json::json!({ "user_id": cfg.profile.user_id }),
        );
        Ok(cfg)
    }

    pub fn rotate_admin_master_key(&mut self) -> Result<String, CoreError> {
        let mut cfg = load_admin_config(&self.admin_paths)?;
        let new_ref = reencrypt_admin_credentials(&self.key_store, &mut cfg)?;
        self.save_admin_registration(cfg)?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "cuprum-core",
            "admin_master_key_rotated",
            "Rotated local AES-256-GCM master encryption key and re-encrypted admin.json credentials",
            &serde_json::json!({ "new_key_reference": new_ref }),
        );
        Ok(new_ref)
    }

    pub fn delete_admin_registration(&mut self) -> Result<(), CoreError> {
        let uid = load_admin_config(&self.admin_paths)
            .ok()
            .map(|c| c.profile.user_id);
        delete_admin_profile(&self.admin_paths, Some(&self.state_conn), uid.as_deref())?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "warn",
            "cuprum-core",
            "admin_profile_deleted",
            "Deleted local admin profile configuration",
            &serde_json::json!({ "user_id": uid }),
        );
        Ok(())
    }

    pub fn load_admin_registration(&self) -> Result<AdminConfig, CoreError> {
        Ok(load_admin_config(&self.admin_paths)?)
    }

    pub fn admin_paths(&self) -> &AdminStoragePaths {
        &self.admin_paths
    }

    pub fn admin_key_store(&self) -> &security_manager::MasterKeyStore {
        &self.key_store
    }

    pub fn validate_admin_and_config(&self) -> serde_json::Value {
        let mut errors = Vec::new();
        let mut encryption_decryptable: Option<bool> = None;
        let mut admin_valid = false;
        let mut schema_version: Option<String> = None;
        let mut sync_status: Option<String> = None;

        match load_admin_config(&self.admin_paths) {
            Ok(cfg) => {
                schema_version = Some(cfg.schema_version.clone());
                sync_status = Some(cfg.storage.sync_status.clone());
                match decrypt_admin_google_credentials(&self.key_store, &cfg) {
                    Ok(_) => {
                        admin_valid = true;
                        if cfg.google.encrypted_picker_api_key.is_some()
                            || cfg.google.encrypted_google_api_key.is_some()
                        {
                            encryption_decryptable = Some(true);
                        }
                    }
                    Err(e) => {
                        encryption_decryptable = Some(false);
                        errors.push(security_manager::redact_secrets(&e.to_string()));
                    }
                }
            }
            Err(e) => {
                errors.push(security_manager::redact_secrets(&e.to_string()));
            }
        }

        serde_json::json!({
            "valid": errors.is_empty() && admin_valid,
            "admin_config_valid": admin_valid,
            "schema_version": schema_version,
            "sync_status": sync_status,
            "encryption_decryptable": encryption_decryptable,
            "local_config_path": self.admin_paths.config_path.display().to_string(),
            "backup_exists": self.admin_paths.backup_path.exists(),
            "key_backend": self.key_store.backend_kind(),
            "active_key_reference": self.key_store.active_key_reference().ok().flatten(),
            "errors": errors,
        })
    }

    pub fn credentials_status(&self) -> serde_json::Value {
        let active_key_ref = self.key_store.active_key_reference().ok().flatten();
        let backend_kind = self.key_store.backend_kind();
        let os_user = self.key_store.os_user_id().to_string();
        match load_admin_config(&self.admin_paths) {
            Ok(cfg) => {
                let decrypt_ok = decrypt_admin_google_credentials(&self.key_store, &cfg).is_ok();
                let third_party: Vec<String> =
                    cfg.third_party_credentials.keys().cloned().collect();
                serde_json::json!({
                    "os_user_id": os_user,
                    "key_backend": backend_kind,
                    "active_key_reference": active_key_ref,
                    "registered": true,
                    "picker_api_key_configured": cfg.google.encrypted_picker_api_key.is_some(),
                    "google_api_key_configured": cfg.google.encrypted_google_api_key.is_some(),
                    "third_party_keys": third_party,
                    "decryptable": decrypt_ok,
                })
            }
            Err(_) => serde_json::json!({
                "os_user_id": os_user,
                "key_backend": backend_kind,
                "active_key_reference": active_key_ref,
                "registered": false,
                "picker_api_key_configured": false,
                "google_api_key_configured": false,
                "third_party_keys": [],
                "decryptable": false,
            }),
        }
    }

    pub fn export_admin_recovery_bundle(
        &self,
        passphrase: &str,
    ) -> Result<security_manager::MasterKeyRecoveryBundle, CoreError> {
        let key_ref = self
            .key_store
            .active_key_reference()
            .map_err(AdminConfigError::from)?
            .ok_or(AdminConfigError::NotRegistered)?;
        Ok(self
            .key_store
            .export_recovery_bundle(&key_ref, passphrase)
            .map_err(AdminConfigError::from)?)
    }

    pub fn import_admin_recovery_bundle(
        &mut self,
        bundle: &security_manager::MasterKeyRecoveryBundle,
        passphrase: &str,
    ) -> Result<String, CoreError> {
        let key_ref = self
            .key_store
            .import_recovery_bundle(bundle, passphrase, true)
            .map_err(AdminConfigError::from)?;
        if let Ok(cfg) = load_admin_config(&self.admin_paths) {
            let _ = decrypt_admin_google_credentials(&self.key_store, &cfg)?;
        }
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "cuprum-core",
            "admin_master_key_imported",
            "Imported AES-256-GCM master key recovery bundle into local keystore",
            &serde_json::json!({ "key_reference": key_ref }),
        );
        Ok(key_ref)
    }

    pub fn sync_admin_registration_to_drive(
        &mut self,
        bridge: &dyn ExternalAdapterBridge,
        environment: &str,
    ) -> Result<AdminConfig, CoreError> {
        let cfg = load_admin_config(&self.admin_paths)?;
        if !cfg.storage.drive_synchronization {
            return Err(CoreError::AdminConfig(AdminConfigError::Validation {
                field: "storage.drive_synchronization".to_string(),
                message: "Google Drive synchronization is disabled in admin.json".to_string(),
            }));
        }
        let payload_cfg = build_drive_sync_payload(&cfg)?;
        let req_payload = serde_json::json!({
            "environment": environment,
            "account_sub": cfg.authentication.provider_subject,
            "account_email": cfg.authentication.account_email,
            "folder_id": cfg.google.drive_folder.folder_id,
            "existing_file_id": cfg.storage.drive_file_id,
            "admin_config": payload_cfg,
        });
        match self.invoke_external_service(
            bridge,
            "google_drive",
            "upload_admin_config",
            false,
            req_payload,
            Duration::from_secs(45),
            1,
        ) {
            Ok(resp) => {
                let fid = resp.data.get("file_id").and_then(|v| v.as_str());
                let sha = resp.data.get("sha256").and_then(|v| v.as_str());
                self.mark_admin_sync_result("synced", fid, sha, None)
            }
            Err(err) => {
                let _ = self.mark_admin_sync_result("pending", None, None, Some(&err.to_string()));
                Err(err)
            }
        }
    }

    pub fn update_colab_capabilities(&mut self, caps: ColabCapabilities) {
        self.colab_caps = caps;
    }

    pub fn colab_capabilities(&self) -> &ColabCapabilities {
        &self.colab_caps
    }

    pub fn get_category(&self, category_id: &str) -> Result<&CategoryRecord, CoreError> {
        Ok(self.registry.get_category(category_id)?)
    }

    pub fn get_tool(&self, tool_id: &str) -> Result<&ToolRecord, CoreError> {
        Ok(self.registry.get_tool(tool_id)?)
    }

    pub fn query_registry(&self, search: &str) -> Vec<&ToolRecord> {
        let q = search.to_ascii_lowercase();
        self.registry
            .registry()
            .categories
            .iter()
            .flat_map(|c| c.tools.iter())
            .filter(|t| {
                t.tool_id.to_ascii_lowercase().contains(&q)
                    || t.name.to_ascii_lowercase().contains(&q)
                    || t.purpose.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn resolve_tool_dependencies(
        &self,
        tool_ids: &[String],
        pins: &HashMap<String, String>,
    ) -> Result<ResolutionPlan, CoreError> {
        Ok(resolve_dependencies(&self.registry, tool_ids, pins)?)
    }

    pub fn resolve_pod(
        &self,
        pod_or_category: &str,
        requested_tool_ids: Option<&[String]>,
    ) -> Result<PodResolutionPlan, CoreError> {
        Ok(resolve_pod_dependencies(
            &self.registry,
            &self.repo_root,
            pod_or_category,
            requested_tool_ids,
        )?)
    }

    pub fn host_and_env_diagnostics(&self) -> (HostDiagnosticsReport, LocalEnvironmentSnapshot) {
        discover_host_and_env(Some(&self.layout.workspace_root))
    }

    pub fn doctor_checks(&self) -> (Vec<PreflightCheckItem>, RootlessPodmanHealth, String) {
        let (host, env_snap) = self.host_and_env_diagnostics();
        self.doctor_checks_with_context(&host, &env_snap)
    }

    pub fn doctor_checks_with_context(
        &self,
        host: &HostDiagnosticsReport,
        env_snap: &LocalEnvironmentSnapshot,
    ) -> (Vec<PreflightCheckItem>, RootlessPodmanHealth, String) {
        let mut checks = Vec::new();
        let podman_health = check_rootless_podman_health_cached(
            host.podman_version.as_deref(),
            host.buildah_version.as_deref(),
            host.skopeo_version.as_deref(),
        );
        let tool_count = self.registry.sqlite_tool_count().unwrap_or(0);

        let arch_rep = &host.architecture_report;
        checks.push(PreflightCheckItem {
            name: "architecture_preflight".to_string(),
            status: if arch_rep.architecture_consistent {
                "PASS"
            } else {
                "FAIL"
            }
            .to_string(),
            detail: format!(
                "host={} ({}) exec={} ({:?}) container={:?} consistent={}",
                arch_rep.host.architecture,
                arch_rep.host.process_architecture,
                arch_rep.execution.kernel_architecture,
                arch_rep.execution.package_architecture,
                arch_rep.container.target_architecture,
                arch_rep.architecture_consistent
            ),
        });

        checks.push(PreflightCheckItem {
            name: "sqlite_registry".to_string(),
            status: if tool_count >= 137 { "PASS" } else { "WARNING" }.to_string(),
            detail: format!("{tool_count} tool records loaded in SQLite"),
        });

        let lp = &host.linux_platform;
        let platform_status = match lp.tier {
            environment_engine::PlatformSupportTier::Tier1Tested
            | environment_engine::PlatformSupportTier::Tier2CapabilityCompatible => "PASS",
            environment_engine::PlatformSupportTier::Tier3UnsupportedOrBlocked => "FAIL",
        };
        checks.push(PreflightCheckItem {
            name: "linux_execution_platform".to_string(),
            status: platform_status.to_string(),
            detail: format!(
                "distro={} {:?} version={:?} libc={} init={:?} pm={:?} tier={:?} wsl_preferred={:?}",
                lp.os_release.id,
                lp.family,
                lp.os_release.version_id,
                lp.libc.kind,
                lp.init_system,
                lp.package_manager,
                lp.tier,
                host.wsl.preferred_distro
            ),
        });

        checks.push(PreflightCheckItem {
            name: "rootless_podman_buildah_skopeo".to_string(),
            status: if podman_health.healthy {
                "PASS"
            } else {
                "FAIL"
            }
            .to_string(),
            detail: format!(
                "podman={} buildah={} skopeo={} unshare={} subuid={} subgid={} driver={:?}",
                podman_health.podman_available,
                podman_health.buildah_available,
                podman_health.skopeo_available,
                podman_health.podman_unshare_ok,
                podman_health.subuid_configured,
                podman_health.subgid_configured,
                podman_health.storage_driver
            ),
        });

        let venv_py = Path::new("/opt/cuprum/venv/bin/python");
        let (venv_status, venv_detail) = if !venv_py.exists() {
            (
                "FAIL".to_string(),
                "/opt/cuprum/venv/bin/python present=false".to_string(),
            )
        } else {
            let import_ok = container_manager::execute_command_with_timeout(
                "/opt/cuprum/venv/bin/python",
                &[
                    "-c".to_string(),
                    "import jsonschema, yaml, google.auth".to_string(),
                ],
                None,
                &[],
                Duration::from_secs(5),
            )
            .map(|r| r.exit_code == 0)
            .unwrap_or(false);
            (
                if import_ok { "PASS" } else { "FAIL" }.to_string(),
                format!(
                    "/opt/cuprum/venv/bin/python present=true imports_ok={import_ok} (jsonschema,pyyaml,google-auth)"
                ),
            )
        };
        checks.push(PreflightCheckItem {
            name: "python_isolated_venv".to_string(),
            status: venv_status,
            detail: venv_detail,
        });

        let install_yaml = self.layout.workspace_root.join("config/installation.yaml");
        checks.push(PreflightCheckItem {
            name: "workspace_configuration".to_string(),
            status: if install_yaml.exists() {
                "PASS"
            } else {
                "WARNING"
            }
            .to_string(),
            detail: format!(
                "workspace_root={} installation_yaml={}",
                self.layout.workspace_root.display(),
                install_yaml.exists()
            ),
        });

        // Optional capabilities must remain explicit non-blocking statuses
        let gpu_present = env_snap.gpu.is_some();
        checks.push(PreflightCheckItem {
            name: "gpu_cuda".to_string(),
            status: if gpu_present {
                "PASS"
            } else {
                "NOT CONFIGURED"
            }
            .to_string(),
            detail: match &env_snap.gpu {
                Some(g) => format!("GPU={} cuda={:?}", g.name, g.cuda_version),
                None => "No local NVIDIA/CUDA GPU detected (CPU workloads unaffected).".to_string(),
            },
        });

        let drive_acct = self.drive_store.account_status("prod").ok();
        let drive_connected = drive_acct.as_ref().is_some_and(|a| a.connected);
        let folder_id = if drive_connected {
            drive_acct
                .as_ref()
                .and_then(|a| a.account_email.as_deref())
                .and_then(|email| {
                    self.drive_store
                        .get_folder_binding("prod", email)
                        .ok()
                        .flatten()
                })
                .map(|b| b.folder_id)
        } else {
            None
        };
        checks.push(PreflightCheckItem {
            name: "google_drive_sync".to_string(),
            status: if drive_connected && folder_id.is_some() {
                "PASS"
            } else {
                "NOT CONFIGURED"
            }
            .to_string(),
            detail: match folder_id {
                Some(fid) => format!("Connected folder={fid}"),
                None => {
                    "Google Drive folder sync not configured (local-first mode active).".to_string()
                }
            },
        });

        checks.push(PreflightCheckItem {
            name: "google_colab".to_string(),
            status: if self.colab_caps.authenticated {
                "PASS"
            } else {
                "NOT CONFIGURED"
            }
            .to_string(),
            detail: if self.colab_caps.authenticated {
                "Google Colab authenticated".to_string()
            } else {
                "Google Colab remote offload not configured (local execution ready).".to_string()
            },
        });

        let overall = summarize_check_statuses(&checks);
        (checks, podman_health, overall)
    }

    pub fn preflight_check(&self, target: Option<&str>) -> Result<PreflightReport, CoreError> {
        let (mut checks, podman_health, _) = self.doctor_checks();
        let mut pod_resolution = None;
        let resolved_target = target.unwrap_or("common").trim().to_string();

        if let Some(raw_target) = target.map(str::trim).filter(|s| !s.is_empty()) {
            let is_direct_tool = self.registry.get_tool(raw_target).is_ok()
                && normalize_pod_image_name(raw_target) == raw_target.to_ascii_lowercase()
                && !raw_target.to_ascii_lowercase().starts_with("cuprum-");
            if is_direct_tool {
                let tool = self.registry.get_tool(raw_target)?;
                if tool.proprietary_restrictions.is_proprietary
                    && !tool.proprietary_restrictions.redistribution_allowed
                {
                    checks.push(PreflightCheckItem {
                        name: format!("license_policy:{}", tool.tool_id),
                        status: "FAIL".to_string(),
                        detail: "Tool is LICENSE RESTRICTED (proprietary); automated install/bundling blocked.".to_string(),
                    });
                } else {
                    let plan = self.resolve_pod(
                        &tool.container.category_image,
                        Some(std::slice::from_ref(&tool.tool_id)),
                    )?;
                    for c in &plan.conflicts {
                        checks.push(PreflightCheckItem {
                            name: format!("conflict:{}", c.id),
                            status: "WARNING".to_string(),
                            detail: format!("{} -> {}", c.description, c.resolution),
                        });
                    }
                    let status = self.library_tool_status(&tool.tool_id)?;
                    let image_present = status.container_digest.is_some();
                    checks.push(PreflightCheckItem {
                        name: format!("tool_readiness:{}", tool.tool_id),
                        status: if status.installed {
                            "PASS"
                        } else if image_present {
                            "WARNING"
                        } else {
                            "UNVERIFIED"
                        }
                        .to_string(),
                        detail: format!(
                            "image={} image_present={} installed={}",
                            status.container_image, image_present, status.installed
                        ),
                    });
                    pod_resolution = Some(plan);
                }
            } else {
                let plan = self.resolve_pod(raw_target, None)?;
                let local_images = self.containers.inspect_local_images().unwrap_or_default();
                let image_prefix = format!("localhost/{}", plan.target_pod);
                let image_present = local_images.iter().any(|img| {
                    img.image_name == plan.target_pod
                        || img.image_name.starts_with(&image_prefix)
                        || img.image_name.contains(&plan.target_pod)
                });
                checks.push(PreflightCheckItem {
                    name: format!("pod_image:{}", plan.target_pod),
                    status: if image_present { "PASS" } else { "UNVERIFIED" }.to_string(),
                    detail: format!(
                        "image={} present_locally={} tools={} apt_deps={} py_deps={}",
                        plan.target_pod,
                        image_present,
                        plan.ordered_tool_ids.len(),
                        plan.pod_apt_packages.len(),
                        plan.pod_python_packages.len()
                    ),
                });
                for c in &plan.conflicts {
                    checks.push(PreflightCheckItem {
                        name: format!("conflict:{}", c.id),
                        status: "WARNING".to_string(),
                        detail: format!("{} -> {}", c.description, c.resolution),
                    });
                }
                if !plan.skipped_license_restricted.is_empty() {
                    checks.push(PreflightCheckItem {
                        name: "skipped_license_restricted".to_string(),
                        status: "WARNING".to_string(),
                        detail: format!(
                            "Excluded LICENSE RESTRICTED tool(s): {}",
                            plan.skipped_license_restricted.join(", ")
                        ),
                    });
                }
                pod_resolution = Some(plan);
            }
        }

        let overall_status = summarize_check_statuses(&checks);
        Ok(PreflightReport {
            target: resolved_target,
            overall_status,
            pod_resolution,
            podman_health,
            checks,
        })
    }

    pub fn incomplete_registry_records(&self) -> Vec<MissingMetadataReport> {
        self.registry.detect_incomplete_records()
    }

    pub fn inspect_environment(&self) -> LocalEnvironmentSnapshot {
        discover_local_environment()
    }

    pub fn storage_status(&self) -> StorageBudgetReport {
        self.storage.evaluate()
    }

    pub fn refresh_storage_usage(&mut self) -> StorageBudgetReport {
        let measured = measure_workspace_storage_usage(&self.layout, &self.state_conn);
        self.storage.update_measured_usage(measured);
        self.storage.evaluate()
    }

    pub fn reserve_staging(&mut self, bytes: u64) -> Result<StorageBudgetReport, CoreError> {
        let rep = self.storage.reserve_staging(bytes)?;
        let res_id = Uuid::new_v4().to_string();
        let now = jiff::Timestamp::now().to_string();
        self.state_conn.execute(
            "INSERT INTO storage_reservations (reservation_id, bucket, bytes, reason, created_at) VALUES (?1, 'simulation_temp', ?2, 'staging_reservation', ?3)",
            rusqlite::params![res_id, bytes as i64, now],
        )?;
        Ok(rep)
    }

    pub fn release_staging(&mut self, bytes: u64) -> StorageBudgetReport {
        let mut to_release = bytes as i64;
        let list: Vec<(String, i64)> = self
            .state_conn
            .prepare("SELECT reservation_id, bytes FROM storage_reservations WHERE bucket = 'simulation_temp' ORDER BY created_at DESC")
            .ok()
            .and_then(|mut stmt| {
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                    .ok()
                    .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();
        for (rid, rbytes) in list {
            if to_release <= 0 {
                break;
            }
            if rbytes <= to_release {
                let _ = self.state_conn.execute(
                    "DELETE FROM storage_reservations WHERE reservation_id = ?1",
                    rusqlite::params![rid],
                );
                to_release -= rbytes;
            } else {
                let _ = self.state_conn.execute(
                    "UPDATE storage_reservations SET bytes = ?2 WHERE reservation_id = ?1",
                    rusqlite::params![rid, rbytes - to_release],
                );
                to_release = 0;
            }
        }
        self.storage.release_staging(bytes)
    }

    pub fn cleanup_storage_preview(&self, buckets: &[String]) -> Result<CleanupPreview, CoreError> {
        Ok(self.storage.cleanup_preview(buckets)?)
    }

    pub fn cleanup_storage_execute(
        &mut self,
        buckets: &[String],
        confirmed: bool,
    ) -> Result<CleanupOutcome, CoreError> {
        let out = self.storage.execute_cleanup(buckets, confirmed)?;
        for b in &out.cleaned_buckets {
            match b.as_str() {
                "podman_cache" => {
                    let _ = container_manager::execute_command_with_timeout(
                        "podman",
                        &["image".to_string(), "prune".to_string(), "-f".to_string()],
                        None,
                        &[],
                        Duration::from_secs(30),
                    );
                    let _ = std::fs::remove_dir_all(self.layout.cache_root.join("containers"));
                }
                "apt_cache" => {
                    let _ = std::fs::remove_dir_all(self.layout.cache_root.join("apt"));
                }
                "git_build_cache" => {
                    let _ = std::fs::remove_dir_all(self.layout.cache_root.join("git"));
                }
                "language_package_caches" | "package_cache" => {
                    let _ = std::fs::remove_dir_all(self.layout.cache_root.join("pip"));
                    let _ = std::fs::remove_dir_all(self.layout.cache_root.join("uv"));
                }
                "colab_staging" => {
                    let _ = std::fs::remove_dir_all(self.layout.cache_root.join("colab"));
                    let _ = self.state_conn.execute(
                        "DELETE FROM storage_reservations WHERE bucket = 'colab_staging'",
                        [],
                    );
                }
                "simulation_temp" | "staging" => {
                    let _ = std::fs::remove_dir_all(self.layout.cache_root.join("tmp"));
                    let _ = self.state_conn.execute(
                        "DELETE FROM storage_reservations WHERE bucket = 'simulation_temp'",
                        [],
                    );
                }
                "installer_staging" => {
                    let _ = std::fs::remove_dir_all(self.layout.cache_root.join("downloads"));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn telemetry_opt_in(&self) -> bool {
        telemetry_opt_in_enabled(&self.state_conn)
    }

    pub fn set_telemetry_opt_in(&mut self, enabled: bool) -> Result<(), CoreError> {
        let now = jiff::Timestamp::now().to_string();
        self.state_conn.execute(
            "INSERT OR REPLACE INTO system_config (key, value_json, updated_at) VALUES ('telemetry_opt_in', ?1, ?2)",
            rusqlite::params![serde_json::to_string(&enabled).unwrap_or_else(|_| "false".into()), now],
        )?;
        Ok(())
    }

    pub fn generate_diagnostic_bundle(
        &self,
        out_path: Option<&Path>,
    ) -> Result<serde_json::Value, CoreError> {
        let (host, env_snap) = self.host_and_env_diagnostics();
        let events =
            list_session_events(&self.state_conn, Some(&self.active_session.session_id), 50)
                .unwrap_or_default();
        let raw_bundle = serde_json::json!({
            "generated_at": jiff::Timestamp::now().to_string(),
            "application": self.app_version_info(),
            "os_user_id": current_rust_os_user_id(),
            "telemetry_opt_in": self.telemetry_opt_in(),
            "schema_version": self.migration_report.current_version,
            "workspace": self.layout,
            "host_diagnostics": host,
            "environment_snapshot": env_snap,
            "storage_budget": self.storage_status(),
            "recent_events": events,
        });
        let redacted_str = security_manager::redact_secrets(
            &serde_json::to_string_pretty(&raw_bundle).unwrap_or_default(),
        );
        let bundle_json: serde_json::Value =
            serde_json::from_str(&redacted_str).unwrap_or(raw_bundle);
        if let Some(p) = out_path {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(p, redacted_str).map_err(|e| CoreError::Config(ConfigError::Io(e)))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600));
            }
        }
        Ok(bundle_json)
    }

    pub fn analyze_and_route(
        &mut self,
        meta: &WorkloadMetadata,
        hybrid_supported: bool,
    ) -> Result<WorkloadAnalysisOutcome, CoreError> {
        let tool = self.registry.get_tool(&meta.tool_id)?.clone();
        let resolution = resolve_dependencies(
            &self.registry,
            std::slice::from_ref(&tool.tool_id),
            &HashMap::new(),
        )?;
        let footprint = analyze_footprint(&tool, meta);
        let local_env = discover_local_environment();
        let colab_input = ColabCapabilityInput {
            authenticated: self.colab_caps.authenticated,
            cpu_available: self.colab_caps.cpu_available,
            gpu_available: self.colab_caps.gpu_available,
            gpu_vram_mb: self.colab_caps.gpu_vram_mb,
            tpu_available: self.colab_caps.tpu_available,
        };
        let routing = evaluate_routing(
            &tool,
            &footprint,
            &local_env,
            &colab_input,
            hybrid_supported,
        );
        self.scheduler.record_analyzed_job_for_user(
            routing.job_id,
            tool.tool_id.clone(),
            current_rust_os_user_id(),
            false,
        );
        self.pending_decisions
            .insert(routing.job_id, (tool.tool_id.clone(), routing.clone()));
        self.telemetry.record(
            TelemetryLevel::Info,
            "workload-analyzer",
            "Analyzed simulation footprint and prepared routing options",
            serde_json::json!({
                "job_id": routing.job_id.to_string(),
                "tool_id": tool.tool_id,
                "recommended": routing.recommended_environment,
            }),
        );
        Ok(WorkloadAnalysisOutcome {
            footprint,
            routing,
            resolution,
        })
    }

    pub fn get_pending_options(&self, job_id: Uuid) -> Result<&RoutingDecision, CoreError> {
        self.pending_decisions
            .get(&job_id)
            .map(|(_, d)| d)
            .ok_or(CoreError::PendingDecisionNotFound(job_id))
    }

    pub fn confirm_and_schedule(
        &mut self,
        confirmation: &ExecutionConfirmation,
    ) -> Result<ScheduledJob, CoreError> {
        let (tool_id, decision) = self
            .pending_decisions
            .get(&confirmation.job_id)
            .ok_or(CoreError::PendingDecisionNotFound(confirmation.job_id))?
            .clone();

        let env = match enforce_confirmation(&decision, confirmation) {
            Ok(env) => env,
            Err(err) => {
                let _ = self
                    .scheduler
                    .reject_job(confirmation.job_id, err.to_string());
                return Err(CoreError::Policy(err));
            }
        };
        let budget = self.storage.evaluate();
        if !budget.staging_allowed {
            return Err(CoreError::Storage(StorageError::BudgetExceeded {
                used_bytes: budget.used_cache_bytes,
                requested_bytes: 0,
                limit_bytes: budget.budget_bytes,
            }));
        }

        let job = self
            .scheduler
            .enqueue_confirmed_job(confirmation.job_id, tool_id, env);
        self.pending_decisions.remove(&confirmation.job_id);
        Ok(job)
    }

    pub fn start_job(&mut self, job_id: Uuid) -> Result<ScheduledJob, CoreError> {
        Ok(self.scheduler.start_job(job_id)?.clone())
    }

    pub fn complete_job(
        &mut self,
        job_id: Uuid,
        exit_code: i32,
    ) -> Result<ScheduledJob, CoreError> {
        Ok(self
            .scheduler
            .complete_job_with_exit(job_id, exit_code)?
            .clone())
    }

    pub fn active_pids_handle(&self) -> std::sync::Arc<std::sync::Mutex<HashMap<Uuid, u32>>> {
        std::sync::Arc::clone(&self.shared_active_pids)
    }

    pub fn cancelled_jobs_handle(
        &self,
    ) -> std::sync::Arc<std::sync::Mutex<std::collections::HashSet<Uuid>>> {
        std::sync::Arc::clone(&self.shared_cancelled_jobs)
    }

    pub fn list_jobs(&self) -> Vec<ScheduledJob> {
        self.scheduler.list_jobs()
    }

    pub fn host_resource_capacity(&self) -> ResourceCapacity {
        let env = discover_local_environment();
        let hw = environment_engine::discover_hardware_inventory();
        ResourceCapacity {
            max_cpu_cores: env.logical_cpu_cores.max(1) as f64,
            max_memory_mb: env.total_ram_mb.unwrap_or(4096).max(2048),
            gpu_slots: hw.gpus.len(),
            max_concurrent_jobs: env.logical_cpu_cores.clamp(1, 4),
        }
    }

    pub fn submit_queued_job(&mut self, sub: JobSubmission) -> Result<ScheduledJob, CoreError> {
        let _ = self.registry.get_tool(&sub.tool_id)?;
        let budget = self.storage.evaluate();
        if !budget.staging_allowed {
            return Err(CoreError::Storage(StorageError::BudgetExceeded {
                used_bytes: budget.used_cache_bytes,
                requested_bytes: 0,
                limit_bytes: budget.budget_bytes,
            }));
        }
        let job = self.scheduler.submit_job(sub)?;
        let exec_id = job
            .execution_id
            .clone()
            .unwrap_or_else(|| format!("sub-{}", job.job_id));
        let _ = record_execution_trace(
            &self.state_conn,
            &job.job_id.to_string(),
            &exec_id,
            ExecutionStage::Submitted,
            "ok",
            &format!(
                "Submitted `{}` with priority={} max_retries={} idempotent={}",
                job.tool_id, job.priority, job.max_retries, job.idempotent
            ),
            None,
        );
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "scheduler-engine",
            "job_submitted",
            &format!(
                "Submitted queued job `{}` for `{}`",
                job.job_id, job.tool_id
            ),
            &serde_json::json!({
                "job_id": job.job_id.to_string(),
                "tool_id": job.tool_id,
                "priority": job.priority,
            }),
        );
        Ok(job)
    }

    pub fn dequeue_next_ready_job(&mut self) -> Result<Option<ScheduledJob>, CoreError> {
        let cap = self.host_resource_capacity();
        Ok(self.scheduler.dequeue_next_ready_job(&cap)?)
    }

    pub fn retry_queued_job(
        &mut self,
        job_id: Uuid,
        confirmed_non_idempotent: bool,
        auto_retry: bool,
    ) -> Result<ScheduledJob, CoreError> {
        let job = self
            .scheduler
            .retry_job(job_id, confirmed_non_idempotent, auto_retry)?;
        let exec_id = job
            .execution_id
            .clone()
            .unwrap_or_else(|| format!("retry-{}-{}", job.job_id, job.retry_count));
        let _ = record_execution_trace(
            &self.state_conn,
            &job.job_id.to_string(),
            &exec_id,
            ExecutionStage::Submitted,
            "requeued",
            &format!("Re-queued `{}` (retry #{})", job.tool_id, job.retry_count),
            None,
        );
        Ok(job)
    }

    pub fn fail_queued_job(&mut self, job_id: Uuid, reason: &str) -> Result<(), CoreError> {
        let exec_id = self
            .scheduler
            .get_job(job_id)
            .ok()
            .and_then(|j| j.execution_id.clone())
            .unwrap_or_else(|| job_id.to_string());
        let tool_id = self
            .scheduler
            .get_job(job_id)
            .map(|j| j.tool_id.clone())
            .unwrap_or_else(|_| "unknown".to_string());
        let _ = self.scheduler.fail_job(job_id, reason);
        let _ = record_execution_log(
            &self.state_conn,
            &job_id.to_string(),
            &exec_id,
            &tool_id,
            "error",
            "scheduler",
            reason,
        );
        let _ = record_execution_trace(
            &self.state_conn,
            &job_id.to_string(),
            &exec_id,
            ExecutionStage::Failure,
            "failed",
            reason,
            None,
        );
        Ok(())
    }

    pub fn queue_status(&self) -> QueueStatusSummary {
        self.scheduler.queue_status()
    }

    pub fn observability_summary(&self) -> Result<ObservabilitySummary, CoreError> {
        Ok(summarize_and_prune_observability(
            &self.state_conn,
            50_000,
            50_000,
        )?)
    }

    pub fn inspect_job_details(&self, job_id: Uuid) -> Result<serde_json::Value, CoreError> {
        let job = self.scheduler.get_job(job_id)?.clone();
        let jstr = job_id.to_string();
        let traces = list_job_traces(&self.state_conn, &jstr).unwrap_or_default();
        let logs = list_job_logs(&self.state_conn, &jstr, 500).unwrap_or_default();
        let metrics = get_job_metrics(&self.state_conn, &jstr).unwrap_or_default();
        let provenance = get_sqlite_provenance(&self.state_conn, &jstr)
            .ok()
            .flatten();
        Ok(serde_json::json!({
            "job": job,
            "traces": traces,
            "logs_count": logs.len(),
            "metrics": metrics,
            "provenance": provenance,
        }))
    }

    pub fn get_job_logs_and_traces(
        &self,
        job_id: Uuid,
        limit: usize,
    ) -> Result<serde_json::Value, CoreError> {
        let job = self.scheduler.get_job(job_id)?.clone();
        let jstr = job_id.to_string();
        let logs = list_job_logs(&self.state_conn, &jstr, limit.clamp(1, 2000)).unwrap_or_default();
        let traces = list_job_traces(&self.state_conn, &jstr).unwrap_or_default();
        let metrics = get_job_metrics(&self.state_conn, &jstr).unwrap_or_default();
        Ok(serde_json::json!({
            "job_id": jstr,
            "tool_id": job.tool_id,
            "state": job.state,
            "execution_id": job.execution_id,
            "logs": logs,
            "traces": traces,
            "metrics": metrics,
        }))
    }

    pub fn prepare_queued_podman_job(
        &mut self,
        job_id: Uuid,
    ) -> Result<PreparedQueuedPodmanJob, CoreError> {
        let job = self.scheduler.get_job(job_id)?.clone();
        let proj_dir = job
            .project_path
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.layout.projects_root.display().to_string());
        let cmd = if job.command.is_empty() {
            vec!["true".to_string()]
        } else {
            job.command.clone()
        };
        let limits = ResourceLimits {
            cpu_cores: job.resource_request.cpu_cores.unwrap_or(2.0).max(0.5),
            memory_mb: job.resource_request.memory_mb.unwrap_or(2048).max(256),
        };
        let hw_allow = job.resource_request.allow_hardware_access;
        let timeout = Duration::from_secs(
            job.resource_request
                .timeout_secs
                .unwrap_or(300)
                .clamp(5, 3600),
        );
        let (tool, plan, env) =
            self.prepare_local_podman_job(job_id, &proj_dir, &cmd, &limits, hw_allow)?;
        Ok((tool, plan, env, proj_dir, cmd, hw_allow, timeout))
    }

    pub fn prepare_local_podman_job(
        &mut self,
        job_id: Uuid,
        project_host_dir: &str,
        command: &[String],
        limits: &ResourceLimits,
        explicit_privilege_grant: bool,
    ) -> Result<
        (
            ToolRecord,
            container_manager::ContainerInvocationPlan,
            ExecutionEnvironment,
        ),
        CoreError,
    > {
        let job = self.scheduler.get_job(job_id)?.clone();
        self.scheduler.transition(
            job_id,
            JobState::Validating,
            10,
            "Validating tool policy, hardware requirements, and container plan",
        )?;
        let tool = self.registry.get_tool(&job.tool_id)?.clone();
        if tool.proprietary_restrictions.is_proprietary
            && !tool.proprietary_restrictions.redistribution_allowed
        {
            return Err(CoreError::Container(
                ContainerError::ProprietaryRedistributionBlocked(tool.tool_id.clone()),
            ));
        }
        let arch_rep = self.architecture_report(false);
        let preflight_policy = environment_engine::PreflightPolicy {
            container: environment_engine::ContainerRequirement::Required,
            execution: environment_engine::ExecutionRequirement::Required,
            allow_emulation: false,
        };
        environment_engine::ArchitecturePreflightGate::validate(&arch_rep, preflight_policy)
            .map_err(|e| {
                CoreError::Container(ContainerError::ArchitectureMismatch {
                    target: arch_rep.canonical_target.clone(),
                    reason: e.to_string(),
                })
            })?;
        let target_arch = environment_engine::CanonicalArch::parse(&arch_rep.canonical_target);
        environment_engine::ArchitecturePreflightGate::check_tool_support(
            &tool.tool_id,
            &target_arch,
            &tool.hardware_requirements.architecture,
        )
        .map_err(|e| {
            CoreError::Container(ContainerError::ArchitectureMismatch {
                target: tool.tool_id.clone(),
                reason: e.to_string(),
            })
        })?;
        let exec_id = job
            .execution_id
            .clone()
            .unwrap_or_else(|| job_id.to_string());
        let jid_str = job_id.to_string();
        let _ = record_execution_trace(
            &self.state_conn,
            &jid_str,
            &exec_id,
            ExecutionStage::ArchitecturePreflight,
            "ok",
            &format!(
                "Validated architecture target `{}`",
                target_arch.canonical_id()
            ),
            None,
        );
        let _ = resolver_engine::resolve_dependencies_for_arch(
            &self.registry,
            std::slice::from_ref(&tool.tool_id),
            Some(&target_arch),
            &HashMap::new(),
        )?;
        let _ = record_execution_trace(
            &self.state_conn,
            &jid_str,
            &exec_id,
            ExecutionStage::DependencyResolution,
            "ok",
            &format!("Resolved dependencies for `{}`", tool.tool_id),
            None,
        );
        let expected_img_ref = format!("localhost/{}:latest", tool.container.category_image);
        if let Ok((img_os, img_arch)) = self.containers.inspect_image_platform(&expected_img_ref) {
            environment_engine::ArchitecturePreflightGate::check_image_platform(
                &expected_img_ref,
                img_os.as_deref(),
                img_arch.as_deref(),
                &target_arch,
            )
            .map_err(|e| {
                CoreError::Container(ContainerError::ArchitectureMismatch {
                    target: expected_img_ref.clone(),
                    reason: e.to_string(),
                })
            })?;
        }
        ContainerManager::enforce_hardware_access(&tool, explicit_privilege_grant)?;
        self.scheduler.transition(
            job_id,
            JobState::Preparing,
            15,
            "Preparing Podman container invocation",
        )?;
        let installed_img = tool_library::get_installed_tool(&self.state_conn, &tool.tool_id)
            .ok()
            .flatten()
            .filter(|r| !r.reconcile_needed && r.install_state == "installed")
            .map(|r| r.container_image)
            .unwrap_or_else(|| {
                ContainerManager::resolve_image_ref_for_tool(
                    &self.repo_root,
                    &tool.container.category_image,
                    &tool.tool_id,
                )
                .0
            });
        let mut plan = self.containers.plan_podman_run_with_image(
            &tool,
            &installed_img,
            project_host_dir,
            limits,
            command,
            explicit_privilege_grant,
        )?;
        let container_name = format!("cuprum-{job_id}");
        if plan.args.len() >= 2 && plan.args[0] == "run" && plan.args[1] == "--rm" {
            plan.args
                .splice(2..2, ["--name".to_string(), container_name.clone()]);
        }
        let _ = record_execution_trace(
            &self.state_conn,
            &jid_str,
            &exec_id,
            ExecutionStage::Provisioning,
            "ok",
            &format!("Prepared container image `{installed_img}`"),
            None,
        );
        if let Ok(mut cguard) = self.shared_active_containers.lock() {
            cguard.insert(job_id, container_name);
        }
        self.scheduler.start_job(job_id)?;
        let _ = record_execution_trace(
            &self.state_conn,
            &jid_str,
            &exec_id,
            ExecutionStage::ContainerStart,
            "ok",
            &format!("Started rootless Podman execution for `{}`", tool.tool_id),
            None,
        );
        Ok((tool, plan, job.environment))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finalize_local_podman_job(
        &mut self,
        job_id: Uuid,
        tool: &ToolRecord,
        plan: &container_manager::ContainerInvocationPlan,
        environment: ExecutionEnvironment,
        project_host_dir: &str,
        command: &[String],
        explicit_privilege_grant: bool,
        timeout: Duration,
        res: &ProcessExecutionResult,
    ) -> Result<(), CoreError> {
        self.active_pids.remove(&job_id);
        if let Ok(mut guard) = self.shared_active_pids.lock() {
            guard.remove(&job_id);
        }
        let container_name = self
            .shared_active_containers
            .lock()
            .ok()
            .and_then(|mut guard| guard.remove(&job_id));
        let _ = self.scheduler.attach_process(job_id, res.pid);
        let is_terminal = self
            .scheduler
            .get_job(job_id)
            .is_ok_and(|j| j.state.is_terminal());
        if !is_terminal {
            let _ = self.scheduler.transition(
                job_id,
                JobState::Finalizing,
                90,
                "Finalizing artifacts and execution provenance",
            );
            self.scheduler
                .complete_job_with_exit(job_id, res.exit_code)?;
        }
        let os_user_id = self
            .scheduler
            .get_job(job_id)
            .ok()
            .map(|j| j.os_user_id.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(current_rust_os_user_id);
        let job_snap = self.scheduler.get_job(job_id).ok().cloned();
        let exec_id = job_snap
            .as_ref()
            .and_then(|j| j.execution_id.clone())
            .unwrap_or_else(|| job_id.to_string());
        let jid_str = job_id.to_string();
        for line in res.stdout.lines().take(200) {
            if !line.trim().is_empty() {
                let _ = record_execution_log(
                    &self.state_conn,
                    &jid_str,
                    &exec_id,
                    &tool.tool_id,
                    "info",
                    "stdout",
                    line,
                );
            }
        }
        for line in res.stderr.lines().take(200) {
            if !line.trim().is_empty() {
                let _ = record_execution_log(
                    &self.state_conn,
                    &jid_str,
                    &exec_id,
                    &tool.tool_id,
                    "error",
                    "stderr",
                    line,
                );
            }
        }
        let (collected_artifacts, artifact_bytes) =
            result_manager::collect_directory_artifacts(Path::new(project_host_dir), 256)
                .unwrap_or_default();
        let artifact_paths: Vec<String> = collected_artifacts
            .iter()
            .map(|a| a.path.display().to_string())
            .collect();
        let _ = record_execution_trace(
            &self.state_conn,
            &jid_str,
            &exec_id,
            ExecutionStage::ArtifactCollection,
            "ok",
            &format!(
                "Collected {} output artifact(s) ({} bytes) with SHA-256 checksums",
                collected_artifacts.len(),
                artifact_bytes
            ),
            Some(res.duration_ms as u64),
        );
        let failure_msg = if res.exit_code == 0 {
            None
        } else {
            Some(format!("Podman exit code {}", res.exit_code))
        };
        let _ = self.scheduler.attach_artifacts_and_failure(
            job_id,
            artifact_paths,
            failure_msg.clone(),
        );
        let now_ts = jiff::Timestamp::now();
        let queue_wait_ms = job_snap.as_ref().and_then(|j| {
            j.started_at
                .and_then(|st| st.duration_since(j.created_at).as_millis().try_into().ok())
        });
        let sample = ExecutionMetricsSample {
            job_id: jid_str.clone(),
            execution_id: exec_id.clone(),
            tool_id: tool.tool_id.clone(),
            queue_wait_ms,
            run_duration_ms: Some(res.duration_ms as u64),
            peak_ram_mb: None,
            stdout_bytes: res.stdout.len() as u64,
            stderr_bytes: res.stderr.len() as u64,
            artifact_bytes,
            artifact_count: collected_artifacts.len(),
            exit_code: res.exit_code,
            measured: true,
            recorded_at: now_ts.to_string(),
        };
        let _ = record_execution_metrics(&self.state_conn, &sample);
        let _ = record_execution_trace(
            &self.state_conn,
            &jid_str,
            &exec_id,
            if res.exit_code == 0 {
                ExecutionStage::Completion
            } else {
                ExecutionStage::Failure
            },
            if res.exit_code == 0 {
                "completed"
            } else {
                "failed"
            },
            &format!(
                "Completed in {}ms with exit_code={}",
                res.duration_ms, res.exit_code
            ),
            Some(res.duration_ms as u64),
        );
        let _ = summarize_and_prune_observability(&self.state_conn, 50_000, 50_000);
        let installed_rec = get_tool_installation(&self.state_conn, &tool.tool_id)
            .ok()
            .flatten();
        let persistent = PersistentExecutionProvenance {
            job_id: job_id.to_string(),
            session_id: self.active_session.session_id.clone(),
            os_user_id,
            tool_id: tool.tool_id.clone(),
            tool_version: installed_rec
                .as_ref()
                .and_then(|r| r.installed_version.clone()),
            execution_environment: format!("{environment:?}").to_ascii_lowercase(),
            container_id: container_name,
            container_image: Some(format!("localhost/{}:latest", plan.category_image)),
            image_digest: installed_rec.and_then(|r| r.image_digest),
            podman_version: ContainerManager::probe_podman_version(),
            dependencies: tool.dependencies.clone(),
            execution_config: serde_json::json!({
                "command": command,
                "explicit_privilege_grant": explicit_privilege_grant,
                "timeout_secs": timeout.as_secs(),
                "execution_id": exec_id,
            }),
            hardware: serde_json::to_value(discover_local_environment())
                .unwrap_or(serde_json::Value::Null),
            inputs: serde_json::json!({ "project_host_dir": project_host_dir }),
            outputs: serde_json::json!({
                "stdout_bytes": res.stdout.len(),
                "stderr_bytes": res.stderr.len(),
                "artifact_bytes": artifact_bytes,
                "artifacts": collected_artifacts,
            }),
            exit_code: res.exit_code,
            completed_at: jiff::Timestamp::now().to_string(),
        };
        if res.exit_code != 0 {
            if let Some(j) = self.scheduler.get_job(job_id).ok().cloned() {
                if j.idempotent && j.retry_count < j.max_retries {
                    let _ = self.scheduler.retry_job(job_id, false, true);
                }
            }
        }
        save_sqlite_provenance(&self.state_conn, &persistent)?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            if res.exit_code == 0 { "info" } else { "error" },
            "container-manager",
            "podman_job_finished",
            &format!("Executed local Podman job for tool `{}`", tool.tool_id),
            &serde_json::json!({ "job_id": job_id.to_string(), "exit_code": res.exit_code }),
        );
        Ok(())
    }

    pub fn run_local_podman_job(
        &mut self,
        job_id: Uuid,
        project_host_dir: &str,
        command: &[String],
        limits: &ResourceLimits,
        explicit_privilege_grant: bool,
        timeout: Duration,
    ) -> Result<ProcessExecutionResult, CoreError> {
        let (tool, plan, environment) = self.prepare_local_podman_job(
            job_id,
            project_host_dir,
            command,
            limits,
            explicit_privilege_grant,
        )?;
        let pid_map = std::sync::Arc::clone(&self.shared_active_pids);
        let res = self
            .containers
            .execute_podman_plan_with_pid(&plan, None, timeout, |pid| {
                if let Ok(mut guard) = pid_map.lock() {
                    guard.insert(job_id, pid);
                }
            });
        match res {
            Ok(outcome) => {
                self.finalize_local_podman_job(
                    job_id,
                    &tool,
                    &plan,
                    environment,
                    project_host_dir,
                    command,
                    explicit_privilege_grant,
                    timeout,
                    &outcome,
                )?;
                Ok(outcome)
            }
            Err(err) => {
                self.active_pids.remove(&job_id);
                if let Ok(mut guard) = self.shared_active_pids.lock() {
                    guard.remove(&job_id);
                }
                self.cleanup_local_container(job_id);
                let _ = self.scheduler.complete_job_with_exit(job_id, -1);
                Err(err.into())
            }
        }
    }

    pub fn validate_hybrid(&self, graph: &HybridWorkflowGraph) -> Result<(), CoreError> {
        Ok(validate_hybrid_workflow(graph)?)
    }

    pub fn cleanup_local_container(&mut self, job_id: Uuid) {
        if let Some(container_name) = self
            .shared_active_containers
            .lock()
            .ok()
            .and_then(|mut guard| guard.remove(&job_id))
        {
            if ContainerManager::probe_podman_version().is_some() {
                let _ = container_manager::execute_command_with_timeout(
                    "podman",
                    &["rm".to_string(), "-f".to_string(), container_name],
                    None,
                    &[],
                    Duration::from_secs(5),
                );
            }
        }
    }

    pub fn cancel_job_nonblocking_prepare(
        &mut self,
        job_id: Uuid,
    ) -> Result<(ScheduledJob, Option<u32>, Option<String>), CoreError> {
        if let Ok(mut cancelled) = self.shared_cancelled_jobs.lock() {
            cancelled.insert(job_id);
        }
        let pid = self.active_pids.remove(&job_id).or_else(|| {
            self.shared_active_pids
                .lock()
                .ok()
                .and_then(|mut guard| guard.remove(&job_id))
        });
        let container_name = self
            .shared_active_containers
            .lock()
            .ok()
            .and_then(|mut guard| guard.remove(&job_id));
        let job = self.scheduler.cancel_job(job_id)?.clone();
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "warn",
            "scheduler-engine",
            "job_cancelled",
            &format!("Cancelled job `{job_id}`"),
            &serde_json::json!({ "job_id": job_id.to_string() }),
        );
        Ok((job, pid, container_name))
    }

    pub fn cancel_job(&mut self, job_id: Uuid) -> Result<ScheduledJob, CoreError> {
        if let Ok(mut cancelled) = self.shared_cancelled_jobs.lock() {
            cancelled.insert(job_id);
        }
        if let Some(pid) = self.active_pids.remove(&job_id) {
            let _ = ContainerManager::terminate_pid(pid);
        }
        if let Ok(mut guard) = self.shared_active_pids.lock() {
            if let Some(pid) = guard.remove(&job_id) {
                let _ = ContainerManager::terminate_pid(pid);
            }
        }
        self.cleanup_local_container(job_id);
        let job = self.scheduler.cancel_job(job_id)?.clone();
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "warn",
            "scheduler-engine",
            "job_cancelled",
            &format!("Cancelled job `{job_id}`"),
            &serde_json::json!({ "job_id": job_id.to_string() }),
        );
        Ok(job)
    }

    pub fn job_status(&self, job_id: Uuid) -> Result<ScheduledJob, CoreError> {
        Ok(self.scheduler.get_job(job_id)?.clone())
    }

    pub fn record_provenance(
        &mut self,
        job_id: Uuid,
        provenance: ExecutionProvenance,
    ) -> Result<(), CoreError> {
        let installed_rec = get_tool_installation(&self.state_conn, &provenance.tool_id)
            .ok()
            .flatten();
        let persistent = PersistentExecutionProvenance {
            job_id: job_id.to_string(),
            session_id: self.active_session.session_id.clone(),
            os_user_id: current_rust_os_user_id(),
            tool_id: provenance.tool_id.clone(),
            tool_version: installed_rec
                .as_ref()
                .and_then(|r| r.installed_version.clone()),
            execution_environment: provenance.execution_environment.clone(),
            container_id: None,
            container_image: provenance.container_image.clone(),
            image_digest: installed_rec.and_then(|r| r.image_digest),
            podman_version: ContainerManager::probe_podman_version(),
            dependencies: self
                .registry
                .get_tool(&provenance.tool_id)
                .map(|t| t.dependencies.clone())
                .unwrap_or_default(),
            execution_config: serde_json::json!({
                "log_path": provenance.log_path,
                "measured_consumption": provenance.measured_consumption,
            }),
            hardware: serde_json::to_value(discover_local_environment())
                .unwrap_or(serde_json::Value::Null),
            inputs: serde_json::json!({}),
            outputs: serde_json::to_value(&provenance.artifacts).unwrap_or(serde_json::Value::Null),
            exit_code: provenance.exit_code,
            completed_at: provenance.completed_at.to_string(),
        };
        save_sqlite_provenance(&self.state_conn, &persistent)?;
        self.provenance_records.insert(job_id, provenance);
        Ok(())
    }

    pub fn get_provenance(&self, job_id: Uuid) -> Option<&ExecutionProvenance> {
        self.provenance_records.get(&job_id)
    }

    pub fn get_persistent_provenance(
        &self,
        job_id: &str,
    ) -> Result<Option<PersistentExecutionProvenance>, CoreError> {
        Ok(get_sqlite_provenance(&self.state_conn, job_id)?)
    }

    pub fn get_workspace_layout(&self) -> WorkspaceLayoutConfig {
        self.layout.clone()
    }

    pub fn set_workspace_layout(
        &mut self,
        layout: WorkspaceLayoutConfig,
        create_dirs: bool,
    ) -> Result<WorkspaceLayoutConfig, CoreError> {
        layout.validate()?;
        if create_dirs {
            layout.ensure_directories()?;
        }
        layout.save_to_sqlite(&self.state_conn)?;
        self.layout = layout.clone();
        if let Ok(mut g) = self.cached_host_diagnostics.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.cached_arch_report.lock() {
            *g = None;
        }
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "cuprum-core",
            "workspace_layout_updated",
            "Updated user-owned workspace layout",
            &serde_json::to_value(&layout).unwrap_or(serde_json::Value::Null),
        );
        Ok(layout)
    }

    pub fn inspect_tool_local(
        &self,
        tool_id: &str,
        requested_version: Option<&str>,
    ) -> Result<ToolEnsureOutcome, CoreError> {
        let local_images = self.containers.inspect_local_images().unwrap_or_default();
        let target_arch = self.resolved_target_arch();
        Ok(inspect_tool_readiness_for_arch(
            &self.state_conn,
            &self.registry,
            tool_id,
            &local_images,
            requested_version,
            &target_arch,
        )?)
    }

    pub fn ensure_tool_installed(
        &mut self,
        tool_id: &str,
        project_assoc: Option<&str>,
        execute_build: bool,
    ) -> Result<ToolEnsureOutcome, CoreError> {
        let arch_rep = self.architecture_report(false);
        if execute_build {
            let policy = environment_engine::PreflightPolicy {
                container: environment_engine::ContainerRequirement::Required,
                execution: environment_engine::ExecutionRequirement::Required,
                allow_emulation: false,
            };
            environment_engine::ArchitecturePreflightGate::validate(&arch_rep, policy).map_err(
                |e| {
                    CoreError::Container(ContainerError::ArchitectureMismatch {
                        target: arch_rep.canonical_target.clone(),
                        reason: e.to_string(),
                    })
                },
            )?;
        }
        let target_arch = self.resolved_target_arch();
        let outcome = ensure_tool_installed_for_arch(
            &self.state_conn,
            &self.registry,
            &mut self.containers,
            tool_id,
            &self.repo_root,
            project_assoc,
            execute_build,
            &target_arch,
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "installer",
            "tool_ensured",
            &format!("Tool `{tool_id}` ensure action: {}", outcome.action),
            &serde_json::json!({
                "tool_id": tool_id,
                "action": outcome.action,
                "image": outcome.container_image,
                "digest": outcome.image_digest,
            }),
        );
        Ok(outcome)
    }

    pub fn start_new_session(
        &mut self,
        account_email: Option<&str>,
    ) -> Result<SessionRecord, CoreError> {
        let env_snap = discover_local_environment();
        let linux_plat = self.linux_platform_report();
        let rec = sessions::start_session_with_os_release(
            &self.state_conn,
            Some(linux_plat.os_release.pretty_name.as_str()),
            env_snap.debian_release.as_deref(),
            account_email,
        )?;
        self.active_session = rec.clone();
        let _ = record_activity_event(
            &self.state_conn,
            &rec.session_id,
            "info",
            "session-manager",
            "session_started",
            "Started new Cuprum session",
            &serde_json::json!({ "session_id": rec.session_id }),
        );
        Ok(rec)
    }

    pub fn session_status(&self) -> SessionRecord {
        get_session(&self.state_conn, &self.active_session.session_id)
            .ok()
            .flatten()
            .unwrap_or_else(|| self.active_session.clone())
    }

    pub fn record_event(
        &self,
        level: &str,
        component: &str,
        event_type: &str,
        message: &str,
        payload: &serde_json::Value,
    ) -> Result<(), CoreError> {
        Ok(record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            level,
            component,
            event_type,
            message,
            payload,
        )?)
    }

    pub fn list_events(
        &self,
        session_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ActivityEventRecord>, CoreError> {
        Ok(list_session_events(&self.state_conn, session_id, limit)?)
    }

    pub fn create_backup(&mut self) -> Result<BackupRecord, CoreError> {
        let rec = create_session_backup(
            &self.state_conn,
            &self.layout,
            &self.active_session.session_id,
            self.state_db_path.as_deref(),
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "backup-manager",
            "backup_created",
            &format!("Created verified session backup `{}`", rec.backup_id),
            &serde_json::to_value(&rec).unwrap_or(serde_json::Value::Null),
        );
        Ok(rec)
    }

    pub fn list_backups(&self, limit: usize) -> Result<Vec<BackupRecord>, CoreError> {
        Ok(list_backups(&self.state_conn, limit)?)
    }

    pub fn restore_backup(
        &mut self,
        archive_path: &Path,
        expected_sha256: Option<&str>,
        target_layout: WorkspaceLayoutConfig,
    ) -> Result<RestoreOutcome, CoreError> {
        let outcome = restore_session_backup(
            Some(&self.state_conn),
            archive_path,
            expected_sha256,
            &target_layout,
        )?;
        self.layout = target_layout;
        let current_arch = self.resolved_target_arch();
        let mut mismatched_tools = Vec::new();
        if let Ok(installed_rows) = tool_library::list_installed_tools(&self.state_conn) {
            for row in installed_rows {
                let recorded = row
                    .target_architecture
                    .as_deref()
                    .or(row.image_architecture.as_deref());
                if let Some(arch_str) = recorded {
                    let is_noarch = arch_str.eq_ignore_ascii_case("noarch")
                        || arch_str.eq_ignore_ascii_case("all");
                    let parsed = environment_engine::CanonicalArch::parse(arch_str);
                    if parsed != current_arch && !is_noarch {
                        mismatched_tools.push(format!("{}:{arch_str}", row.tool_id));
                        let _ = self.state_conn.execute(
                            "UPDATE tool_installations SET update_state = 'rebuild_required_arch_mismatch' WHERE tool_id = ?1",
                            rusqlite::params![row.tool_id],
                        );
                    }
                }
            }
        }
        if !mismatched_tools.is_empty() {
            let _ = record_activity_event(
                &self.state_conn,
                &self.active_session.session_id,
                "warning",
                "backup-manager",
                "backup_architecture_mismatch",
                &format!(
                    "Restored installations require container rebuild for `{}`: {}",
                    current_arch.canonical_id(),
                    mismatched_tools.join(", ")
                ),
                &serde_json::json!({
                    "current_target_architecture": current_arch.canonical_id(),
                    "mismatched_tools": mismatched_tools,
                }),
            );
        }
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "backup-manager",
            "backup_restored",
            &format!("Restored backup into `{}`", outcome.restored_workspace),
            &serde_json::to_value(&outcome).unwrap_or(serde_json::Value::Null),
        );
        Ok(outcome)
    }

    pub fn clean_shutdown(
        &mut self,
        create_backup_archive: bool,
    ) -> Result<Option<BackupRecord>, CoreError> {
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "cuprum-core",
            "clean_shutdown",
            "Flushing session state for clean shutdown",
            &serde_json::json!({ "create_backup": create_backup_archive }),
        );
        mark_session_clean_shutdown(&self.state_conn, &self.active_session.session_id)?;
        if let Some(updated) = get_session(&self.state_conn, &self.active_session.session_id)? {
            self.active_session = updated;
        }
        if create_backup_archive {
            Ok(Some(self.create_backup()?))
        } else {
            Ok(None)
        }
    }

    pub fn record_drive_sync(&mut self, audit: DriveSyncAuditRecord) -> Result<(), CoreError> {
        self.telemetry.record(
            TelemetryLevel::Info,
            "drive-sync",
            "Recorded Google Drive synchronization job",
            serde_json::json!({
                "sync_id": audit.sync_id.to_string(),
                "direction": audit.direction,
                "uploaded": audit.uploaded_count,
                "downloaded": audit.downloaded_count,
                "conflicts": audit.conflict_count,
            }),
        );
        self.drive_store.record_sync_run(
            "prod",
            audit.account_email.as_deref(),
            &audit.direction,
            audit.folder_id.as_deref(),
            audit.uploaded_count,
            audit.downloaded_count,
            0,
            0,
            &audit.sync_status,
            audit.error_message.as_deref(),
            &[],
            false,
        )?;
        Ok(())
    }

    pub fn drive_sync_history(&self) -> Vec<DriveSyncAuditRecord> {
        self.drive_store
            .sync_history("prod", 50)
            .unwrap_or_default()
    }

    pub fn export_registry_json(&self) -> Result<String, CoreError> {
        serde_json::to_string_pretty(self.registry.registry())
            .map_err(|e| CoreError::Registry(RegistryError::Json(e)))
    }

    pub fn host_diagnostics(&self) -> HostDiagnosticsReport {
        if let Ok(guard) = self.cached_host_diagnostics.lock() {
            if let Some(cached) = guard.as_ref() {
                return cached.clone();
            }
        }
        let fresh = discover_host_diagnostics(Some(&self.layout.workspace_root));
        if let Ok(mut guard) = self.cached_host_diagnostics.lock() {
            *guard = Some(fresh.clone());
        }
        fresh
    }

    pub fn architecture_report(&self, allow_emulation: bool) -> ArchitectureReport {
        if !allow_emulation {
            if let Ok(guard) = self.cached_arch_report.lock() {
                if let Some(cached) = guard.as_ref() {
                    return cached.clone();
                }
            }
            let fresh = discover_architecture_report(false);
            if let Ok(mut guard) = self.cached_arch_report.lock() {
                *guard = Some(fresh.clone());
            }
            return fresh;
        }
        discover_architecture_report(true)
    }

    pub fn linux_platform_report(&self) -> environment_engine::LinuxPlatformReport {
        self.host_diagnostics().linux_platform
    }

    pub fn host_platform(&self) -> environment_engine::HostPlatform {
        self.host_diagnostics().host_platform
    }

    pub fn discover_workspace(&self) -> Result<CuprumWorkspaceInfo, CoreError> {
        Ok(discover_workspace_info(None, Some(&self.repo_root), true)?)
    }

    pub fn create_project(
        &mut self,
        name: &str,
        description: &str,
        primary_tool_id: Option<&str>,
    ) -> Result<ProjectRecord, CoreError> {
        if let Some(tid) = primary_tool_id {
            let _ = self.registry.get_tool(tid)?;
        }
        let rec = create_project(
            &self.state_conn,
            &self.layout,
            name,
            description,
            primary_tool_id,
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "project-manager",
            "project_created",
            &format!(
                "Created project `{}` at `{}`",
                rec.name,
                rec.root_path.display()
            ),
            &serde_json::to_value(&rec).unwrap_or(serde_json::Value::Null),
        );
        Ok(rec)
    }

    pub fn create_project_for_actor(
        &mut self,
        actor: &str,
        name: &str,
        description: &str,
        primary_tool_id: Option<&str>,
        idempotency_key: Option<&str>,
    ) -> Result<ProjectRecord, CoreError> {
        if let Some(tid) = primary_tool_id {
            let _ = self.registry.get_tool(tid)?;
        }
        let rec = create_project_for_actor(
            &self.state_conn,
            &self.layout,
            actor,
            name,
            description,
            primary_tool_id,
            idempotency_key,
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "project-manager",
            "project_created",
            &format!(
                "Created project `{}` for actor `{}` at `{}`",
                rec.name,
                rec.owner_user_id,
                rec.root_path.display()
            ),
            &serde_json::to_value(&rec).unwrap_or(serde_json::Value::Null),
        );
        Ok(rec)
    }

    pub fn open_project_for_actor(
        &mut self,
        actor: &str,
        name_or_id: &str,
    ) -> Result<ProjectRecord, CoreError> {
        let rec = open_project_for_actor(&self.state_conn, actor, name_or_id)?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "project-manager",
            "project_opened",
            &format!("Opened project `{}` for actor `{actor}`", rec.name),
            &serde_json::json!({ "project_id": rec.project_id, "actor": actor }),
        );
        Ok(rec)
    }

    pub fn active_project_for_actor(
        &self,
        actor: &str,
    ) -> Result<Option<ProjectRecord>, CoreError> {
        Ok(get_active_project_for_actor(&self.state_conn, actor)?)
    }

    pub fn list_projects_for_actor(&self, actor: &str) -> Result<Vec<ProjectRecord>, CoreError> {
        Ok(list_projects_for_actor(&self.state_conn, actor)?)
    }

    pub fn delete_project_staged(
        &mut self,
        actor: &str,
        name_or_id: &str,
        confirmed: bool,
    ) -> Result<ProjectDeletionOutcome, CoreError> {
        let out =
            delete_project_staged(&self.state_conn, &self.layout, actor, name_or_id, confirmed)?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "project-manager",
            "project_deleted",
            &format!("Tombstoned project `{}` ({})", out.name, out.project_id),
            &serde_json::to_value(&out).unwrap_or(serde_json::Value::Null),
        );
        Ok(out)
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectRecord>, CoreError> {
        Ok(list_projects(&self.state_conn)?)
    }

    pub fn get_project(&self, name_or_id: &str) -> Result<Option<ProjectRecord>, CoreError> {
        Ok(get_project(&self.state_conn, name_or_id)?)
    }

    pub fn get_project_for_actor(
        &self,
        actor: &str,
        name_or_id: &str,
    ) -> Result<Option<ProjectRecord>, CoreError> {
        Ok(get_project_for_actor(&self.state_conn, actor, name_or_id)?)
    }

    pub fn associate_project_tool(
        &mut self,
        name_or_id: &str,
        tool_id: &str,
    ) -> Result<ProjectRecord, CoreError> {
        let _ = self.registry.get_tool(tool_id)?;
        let rec = associate_project_tool(&self.state_conn, name_or_id, tool_id)?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "project-manager",
            "project_tool_associated",
            &format!("Associated tool `{tool_id}` with project `{}`", rec.name),
            &serde_json::json!({ "project_id": rec.project_id, "tool_id": tool_id }),
        );
        Ok(rec)
    }

    pub fn mutation_status(
        &self,
        project_name_or_id: Option<&str>,
    ) -> Result<MutationPolicyStatus, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(inspect_mutation_status(
            &self.state_conn,
            &actor,
            project_name_or_id,
        )?)
    }

    pub fn activate_mutation_mode(
        &self,
        auth_verified: bool,
        project_name_or_id: &str,
        reason: &str,
    ) -> Result<MutationPolicyStatus, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(activate_mutation_mode(
            &self.state_conn,
            &actor,
            auth_verified,
            project_name_or_id,
            reason,
        )?)
    }

    pub fn set_mutation_mode_safeguard(
        &self,
        project_name_or_id: Option<&str>,
        target_mode: MutationMode,
        reason: &str,
    ) -> Result<MutationPolicyStatus, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(set_mutation_mode_safeguard(
            &self.state_conn,
            &actor,
            project_name_or_id,
            target_mode,
            reason,
        )?)
    }

    pub fn grant_mutation_capability(
        &self,
        project_name_or_id: &str,
        principal_id: &str,
        capability: &str,
        max_risk: ActionRiskLevel,
        quota: u64,
        expires_at: Option<&str>,
    ) -> Result<MutationGrantRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(grant_project_capability(
            &self.state_conn,
            &GrantMutationInput {
                grantor: &actor,
                principal_id,
                project_name_or_id,
                capability,
                max_risk,
                quota,
                expires_at,
            },
        )?)
    }

    pub fn revoke_mutation_grant(&self, grant_id: &str, reason: &str) -> Result<(), CoreError> {
        let actor = current_rust_os_user_id();
        Ok(revoke_project_grant(
            &self.state_conn,
            &actor,
            grant_id,
            reason,
        )?)
    }

    pub fn list_mutation_grants(
        &self,
        principal_id: Option<&str>,
        project_id: &str,
    ) -> Result<Vec<MutationGrantRecord>, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(list_grants_for_principal(
            &self.state_conn,
            principal_id.unwrap_or(&actor),
            project_id,
        )?)
    }

    pub fn grant_mutation_approval(&self, input: &GrantApprovalInput<'_>) -> Result<(), CoreError> {
        Ok(grant_mutation_approval(&self.state_conn, input)?)
    }

    pub fn evaluate_mutation(
        &self,
        input: &EvaluateMutationInput<'_>,
    ) -> Result<MutationDecisionOutcome, CoreError> {
        Ok(evaluate_and_record_mutation(&self.state_conn, input)?)
    }

    pub fn list_mutation_audit_events(
        &self,
        project_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MutationAuditRecord>, CoreError> {
        Ok(list_mutation_audit_events(
            &self.state_conn,
            project_id,
            limit,
        )?)
    }

    pub fn bump_mutation_policy_version(&self, project_id: &str) -> Result<u64, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(bump_project_policy_version(
            &self.state_conn,
            &actor,
            project_id,
        )?)
    }

    pub fn context_status(
        &self,
        project_name_or_id: Option<&str>,
    ) -> Result<GraphContextStatus, CoreError> {
        let actor = current_rust_os_user_id();
        let store = SqliteGraphContextStore::new(&self.state_conn);
        Ok(store.status(&actor, project_name_or_id)?)
    }

    pub fn context_reconcile(
        &self,
        project_name_or_id: Option<&str>,
    ) -> Result<GraphReconcileReport, CoreError> {
        let actor = current_rust_os_user_id();
        let store = SqliteGraphContextStore::new(&self.state_conn);
        Ok(store.reconcile_project(&actor, project_name_or_id, &self.registry, &self.layout)?)
    }

    pub fn context_query(
        &self,
        project_name_or_id: Option<&str>,
        entity_kind: Option<GraphEntityKind>,
        label_contains: Option<&str>,
        include_stale: bool,
        limit: usize,
    ) -> Result<Vec<GraphNodeRecord>, CoreError> {
        let actor = current_rust_os_user_id();
        let store = SqliteGraphContextStore::new(&self.state_conn);
        Ok(store.query_nodes(
            &actor,
            project_name_or_id,
            entity_kind,
            label_contains,
            include_stale,
            limit,
        )?)
    }

    pub fn context_traverse(
        &self,
        project_name_or_id: Option<&str>,
        start_node_id: &str,
        max_depth: usize,
        rel_type_filter: Option<&str>,
    ) -> Result<GraphTraversalResult, CoreError> {
        let actor = current_rust_os_user_id();
        let store = SqliteGraphContextStore::new(&self.state_conn);
        Ok(store.traverse(
            &actor,
            project_name_or_id,
            start_node_id,
            max_depth,
            rel_type_filter,
        )?)
    }

    pub fn context_tombstone(
        &self,
        project_name_or_id: &str,
        node_id: &str,
    ) -> Result<(), CoreError> {
        let actor = current_rust_os_user_id();
        let store = SqliteGraphContextStore::new(&self.state_conn);
        Ok(store.tombstone_node(&actor, project_name_or_id, node_id)?)
    }

    pub fn context_purge(&self, project_name_or_id: &str) -> Result<u64, CoreError> {
        let actor = current_rust_os_user_id();
        let store = SqliteGraphContextStore::new(&self.state_conn);
        Ok(store.purge_expired_and_tombstoned(&actor, project_name_or_id)?)
    }

    pub fn context_export(
        &self,
        project_name_or_id: Option<&str>,
    ) -> Result<GraphExportBundle, CoreError> {
        let actor = current_rust_os_user_id();
        let store = SqliteGraphContextStore::new(&self.state_conn);
        Ok(store.export_project_bundle(&actor, project_name_or_id)?)
    }

    pub fn context_import(
        &self,
        project_name_or_id: Option<&str>,
        bundle: &GraphExportBundle,
    ) -> Result<u64, CoreError> {
        let actor = current_rust_os_user_id();
        let store = SqliteGraphContextStore::new(&self.state_conn);
        Ok(store.import_project_bundle(&actor, project_name_or_id, bundle)?)
    }

    pub fn agent_credential_add(
        &self,
        provider: ProviderKind,
        label: &str,
        raw_secret: &str,
        expires_at: Option<&str>,
    ) -> Result<AgentCredentialMetadata, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(add_agent_credential(
            &self.state_conn,
            &self.key_store,
            &actor,
            provider,
            label,
            raw_secret,
            expires_at,
        )?)
    }

    pub fn agent_credential_list(
        &self,
        provider: Option<ProviderKind>,
    ) -> Result<Vec<AgentCredentialMetadata>, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(list_agent_credentials(&self.state_conn, &actor, provider)?)
    }

    pub fn agent_credential_validate(
        &self,
        credential_id: &str,
    ) -> Result<AgentCredentialMetadata, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(validate_agent_credential(
            &self.state_conn,
            &self.key_store,
            &actor,
            credential_id,
            None,
        )?)
    }

    pub fn agent_credential_rotate(
        &self,
        old_credential_id: &str,
        new_raw_secret: &str,
        expires_at: Option<&str>,
    ) -> Result<AgentCredentialMetadata, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(rotate_agent_credential(
            &self.state_conn,
            &self.key_store,
            &actor,
            old_credential_id,
            new_raw_secret,
            expires_at,
        )?)
    }

    pub fn agent_credential_revoke(&self, credential_id: &str) -> Result<(), CoreError> {
        let actor = current_rust_os_user_id();
        Ok(revoke_agent_credential(
            &self.state_conn,
            &actor,
            credential_id,
        )?)
    }

    pub fn agent_preference_set(
        &self,
        input: &SetAgentPreferenceInput<'_>,
    ) -> Result<AgentPreferenceRecord, CoreError> {
        Ok(set_agent_preference(&self.state_conn, input)?)
    }

    pub fn agent_preference_get(
        &self,
        project_name_or_id: Option<&str>,
    ) -> Result<Option<AgentPreferenceRecord>, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(get_effective_agent_preference(
            &self.state_conn,
            &actor,
            project_name_or_id,
        )?)
    }

    pub fn agent_session_create(
        &self,
        project_name_or_id: Option<&str>,
        provider: ProviderKind,
        model_id: &str,
        credential_id: &str,
    ) -> Result<AgentSessionRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(create_agent_session(
            &self.state_conn,
            &self.key_store,
            &actor,
            project_name_or_id,
            provider,
            model_id,
            credential_id,
        )?)
    }

    pub fn agent_session_cancel(&self, session_id: &str) -> Result<(), CoreError> {
        let actor = current_rust_os_user_id();
        Ok(cancel_agent_session(&self.state_conn, &actor, session_id)?)
    }

    pub fn agent_session_invoke(
        &self,
        session_id: &str,
        prompt: &str,
        base_url_override: Option<&str>,
        max_context_nodes: usize,
        timeout_ms: u64,
        auth_verified: bool,
    ) -> Result<AgentInvocationResult, CoreError> {
        let actor = current_rust_os_user_id();
        let prov_raw: String = self
            .state_conn
            .query_row(
                "SELECT provider FROM agent_sessions WHERE session_id = ?1 AND owner_user_id = ?2",
                rusqlite::params![session_id, actor],
                |r| r.get(0),
            )
            .map_err(|e| AgentGatewayError::AccessDenied(format!("session unavailable: {e}")))?;
        let prov = ProviderKind::parse(&prov_raw)?;
        let cancel = CancellationHandle::new();
        let req_in = InvokeAgentSessionInput {
            actor: &actor,
            session_id,
            prompt,
            max_context_nodes,
            timeout_ms,
            max_retries: 2,
            auth_verified,
        };
        if prov == ProviderKind::MockTest {
            let mock = MockProviderAdapter::new(
                ProviderKind::MockTest,
                MockBehavior::Success {
                    reply: "agent-gateway-ok".into(),
                    tool_calls: Vec::new(),
                },
            );
            Ok(invoke_agent_session(
                &self.state_conn,
                &self.key_store,
                &mock,
                &req_in,
                &cancel,
            )?)
        } else {
            let base = base_url_override.unwrap_or(match prov {
                ProviderKind::OpenAi => "https://api.openai.com/v1",
                ProviderKind::Anthropic => "https://api.anthropic.com/v1",
                ProviderKind::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
                ProviderKind::LocalOllama | ProviderKind::MockTest => "http://127.0.0.1:11434/v1",
            });
            let http = OpenAiCompatibleAdapter::new(prov, base);
            Ok(invoke_agent_session(
                &self.state_conn,
                &self.key_store,
                &http,
                &req_in,
                &cancel,
            )?)
        }
    }

    pub fn agent_session_logs(
        &self,
        project_name_or_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AgentProvenanceEntry>, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(list_agent_provenance(
            &self.state_conn,
            &actor,
            project_name_or_id,
            limit,
        )?)
    }

    pub fn device_config_inspect(&self) -> Result<LocalSystemConfigReport, CoreError> {
        let actor = current_rust_os_user_id();
        let probe = LinuxHostProbeSource;
        let inv = probe.probe_local_system(&self.layout.workspace_root);
        let _ = upsert_connected_device(
            &self.state_conn,
            &actor,
            None,
            DeviceOrigin::Local,
            inv.clone(),
            None,
        )?;
        Ok(inv)
    }

    pub fn device_list(
        &self,
        project_name_or_id: Option<&str>,
    ) -> Result<Vec<ConnectedDeviceRecord>, CoreError> {
        let actor = current_rust_os_user_id();
        let probe = LinuxHostProbeSource;
        let inv = probe.probe_local_system(&self.layout.workspace_root);
        let _ = upsert_connected_device(
            &self.state_conn,
            &actor,
            None,
            DeviceOrigin::Local,
            inv,
            None,
        )?;
        Ok(list_visible_devices(
            &self.state_conn,
            &actor,
            project_name_or_id,
        )?)
    }

    pub fn device_register_remote(
        &self,
        project_name_or_id: Option<&str>,
        inventory: LocalSystemConfigReport,
        expires_at: Option<&str>,
    ) -> Result<ConnectedDeviceRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(upsert_connected_device(
            &self.state_conn,
            &actor,
            project_name_or_id,
            DeviceOrigin::RemoteAuthenticated,
            inventory,
            expires_at,
        )?)
    }

    pub fn device_prune_stale(&self) -> Result<u64, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(prune_stale_devices(&self.state_conn, &actor)?)
    }

    pub fn device_sync_graph(&self, project_name_or_id: &str) -> Result<u64, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(sync_devices_to_graph(
            &self.state_conn,
            &actor,
            project_name_or_id,
        )?)
    }

    pub fn connected_acc_add(
        &self,
        input: &ConnectAccountInput<'_>,
    ) -> Result<ConnectedAccountRecord, CoreError> {
        Ok(add_connected_account(
            &self.state_conn,
            &self.key_store,
            input,
        )?)
    }

    pub fn connected_acc_list(
        &self,
        provider: Option<IntegrationProvider>,
    ) -> Result<Vec<ConnectedAccountRecord>, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(list_connected_accounts(&self.state_conn, &actor, provider)?)
    }

    pub fn connected_acc_validate(
        &self,
        account_id: &str,
        required_scopes: &[&str],
    ) -> Result<ConnectedAccountRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(validate_account_for_operation(
            &self.state_conn,
            &self.key_store,
            &actor,
            account_id,
            required_scopes,
        )?)
    }

    pub fn connected_acc_reauth(
        &self,
        account_id: &str,
        new_raw_credential: &str,
        new_scopes: Option<Vec<String>>,
        new_expires_at: Option<&str>,
    ) -> Result<ConnectedAccountRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(reauthenticate_or_replace_credential(
            &self.state_conn,
            &self.key_store,
            &actor,
            account_id,
            new_raw_credential,
            new_scopes,
            new_expires_at,
        )?)
    }

    pub fn connected_acc_select_default(
        &self,
        account_id: &str,
    ) -> Result<ConnectedAccountRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(select_default_connected_account(
            &self.state_conn,
            &actor,
            account_id,
        )?)
    }

    pub fn connected_acc_disconnect(&self, account_id: &str) -> Result<(), CoreError> {
        let actor = current_rust_os_user_id();
        Ok(disconnect_connected_account(
            &self.state_conn,
            &actor,
            account_id,
        )?)
    }

    pub fn connected_acc_github_publish(
        &self,
        req: &GitHubPublishRequest<'_>,
    ) -> Result<GitHubPublishOutcome, CoreError> {
        Ok(execute_github_publish(
            &self.state_conn,
            &self.key_store,
            req,
        )?)
    }

    pub fn connected_acc_sync_graph(&self, project_name_or_id: &str) -> Result<u64, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(sync_accounts_to_graph(
            &self.state_conn,
            &actor,
            project_name_or_id,
        )?)
    }

    pub fn ssh_identity_register(
        &self,
        username: &str,
        auth_source: &str,
        expires_at: Option<&str>,
    ) -> Result<CuprumIdentityRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(register_cuprum_identity(
            &self.state_conn,
            username,
            &actor,
            auth_source,
            expires_at,
        )?)
    }

    pub fn ssh_identity_revoke(&self, username_or_id: &str) -> Result<(), CoreError> {
        Ok(revoke_cuprum_identity(&self.state_conn, username_or_id)?)
    }

    pub fn ssh_profile_register(
        &self,
        profile_name: &str,
        hostname: &str,
        port: u16,
        pinned_host_key_sha256: &str,
        allowed_capabilities: Vec<String>,
    ) -> Result<SshHostProfileRecord, CoreError> {
        Ok(register_ssh_host_profile(
            &self.state_conn,
            profile_name,
            hostname,
            port,
            pinned_host_key_sha256,
            allowed_capabilities,
        )?)
    }

    pub fn ssh_mapping_set(
        &self,
        input: &SshUserMappingInput<'_>,
    ) -> Result<SshUserMappingRecord, CoreError> {
        Ok(set_ssh_user_mapping(&self.state_conn, input)?)
    }

    pub fn ssh_session_open(
        &self,
        selected_username: Option<&str>,
        project_name_or_id: Option<&str>,
        profile_name: &str,
        presented_host_key_sha256: &str,
        remote_workdir: &str,
        expires_at: Option<&str>,
    ) -> Result<SshRemoteSessionRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(open_ssh_session(
            &self.state_conn,
            &OpenSshSessionInput {
                caller_os_actor: &actor,
                selected_username,
                project_name_or_id,
                profile_name,
                presented_host_key_sha256,
                remote_workdir,
                session_expires_at: expires_at,
            },
        )?)
    }

    pub fn ssh_session_status(
        &self,
        session_id: &str,
    ) -> Result<SshRemoteSessionRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(get_ssh_session(&self.state_conn, &actor, session_id)?)
    }

    pub fn ssh_session_transition(
        &self,
        session_id: &str,
        target_state: &str,
    ) -> Result<SshRemoteSessionRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(transition_ssh_session(
            &self.state_conn,
            &actor,
            session_id,
            target_state,
        )?)
    }

    pub fn ssh_session_cleanup(&self) -> Result<u64, CoreError> {
        Ok(cleanup_expired_ssh_sessions(&self.state_conn)?)
    }

    pub fn ssh_audit_list(
        &self,
        cuprum_user_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SshAuditEventRecord>, CoreError> {
        Ok(list_ssh_audit_events(
            &self.state_conn,
            cuprum_user_id,
            limit,
        )?)
    }

    pub fn env_resource_plan(
        &self,
        requirements: &ToolResourceRequirements,
        host: &HostCapacitySnapshot,
        quota: &ProjectResourceQuota,
        project_id_opt: Option<&str>,
    ) -> Result<EnvironmentPreflightReport, CoreError> {
        let active_envs: u32 = match project_id_opt {
            Some(pid) => self
                .state_conn
                .query_row(
                    "SELECT COUNT(*) FROM project_resource_environments WHERE project_id = ?1 AND state IN ('active', 'queued')",
                    rusqlite::params![pid],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0)
                .try_into()
                .unwrap_or(0),
            None => 0,
        };
        Ok(preflight_environment_resources(
            requirements,
            host,
            quota,
            active_envs,
            None,
        )?)
    }

    pub fn env_open(
        &self,
        project_name_or_id: &str,
        requirements: &ToolResourceRequirements,
        host: &HostCapacitySnapshot,
        quota: &ProjectResourceQuota,
        queue_name: &str,
        approval_id: Option<&str>,
    ) -> Result<ProjectEnvironmentRecord, CoreError> {
        let actor = current_rust_os_user_id();
        let sched_owned;
        let sched_ref: Option<&dyn SchedulerAdapter> = if matches!(
            requirements.runtime_kind,
            EnvironmentRuntimeKind::OpenPbsAllocation
        ) {
            sched_owned = scheduler_engine::openpbs::OpenPbsAdapter::system_default();
            Some(&sched_owned)
        } else {
            None
        };
        Ok(open_project_environment(
            &self.state_conn,
            sched_ref,
            &OpenProjectEnvInput {
                caller_os_actor: &actor,
                cuprum_user_id: None,
                project_name_or_id,
                requirements,
                host_capacity: host,
                quota,
                queue_name,
                walltime_secs: 3600,
                approval_id,
                idempotency_key: None,
                expires_at: None,
            },
        )?)
    }

    pub fn env_status(&self, env_id: &str) -> Result<ProjectEnvironmentRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(get_project_environment(&self.state_conn, &actor, env_id)?)
    }

    pub fn env_resize_request(
        &self,
        env_id: &str,
        cpu_cores: u64,
        memory_bytes: u64,
    ) -> Result<ResizeGuidanceReport, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(request_allocation_resize(
            &self.state_conn,
            &actor,
            env_id,
            cpu_cores,
            memory_bytes,
        )?)
    }

    pub fn env_telemetry_record(
        &self,
        env_id: &str,
        observed_used: &MeasuredResourceVector,
        available: &MeasuredResourceVector,
        source: &str,
    ) -> Result<ProjectEnvironmentRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(record_environment_telemetry(
            &self.state_conn,
            &actor,
            env_id,
            observed_used,
            available,
            source,
            DEFAULT_MAX_TELEMETRY_AGE_SECS,
        )?)
    }

    pub fn env_cleanup(&self, env_id: &str) -> Result<ProjectEnvironmentRecord, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(cleanup_project_environment(
            &self.state_conn,
            &actor,
            env_id,
        )?)
    }

    pub fn env_reconcile_orphans(&self) -> Result<u64, CoreError> {
        let actor = current_rust_os_user_id();
        Ok(reconcile_orphaned_environments(&self.state_conn, &actor)?)
    }

    pub fn env_audit_list(
        &self,
        project_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ResourceAuditEventRecord>, CoreError> {
        Ok(list_resource_audit_events(
            &self.state_conn,
            project_id,
            limit,
        )?)
    }

    pub fn cuda_compute_status(&self) -> CudaProbeSnapshot {
        CudaProbeSnapshot::probe_host()
    }

    pub fn cuda_compute_plan(
        &self,
        tool_id: &str,
        explicit_user_authorization: bool,
        cuda_required: bool,
        required_vram_mb: Option<u64>,
    ) -> Result<CudaComputePlan, CoreError> {
        let probe = CudaProbeSnapshot::probe_host();
        let req = CudaWorkloadRequirement::from_tool_profile(
            tool_id,
            explicit_user_authorization,
            cuda_required,
            required_vram_mb,
        );
        Ok(plan_cuda_compute(&probe, &req)?)
    }

    pub fn rocm_compute_status(&self) -> RocmProbeSnapshot {
        RocmProbeSnapshot::probe_host()
    }

    pub fn rocm_compute_plan(
        &self,
        tool_id: &str,
        explicit_user_authorization: bool,
        rocm_required: bool,
        required_vram_mb: Option<u64>,
    ) -> Result<RocmComputePlan, CoreError> {
        let probe = RocmProbeSnapshot::probe_host();
        let req = RocmWorkloadRequirement {
            tool_id: tool_id.to_string(),
            explicit_user_authorization,
            rocm_required,
            required_vram_mb,
        };
        Ok(plan_rocm_compute(&probe, &req)?)
    }

    pub fn inspect_provision(&self) -> Result<DebianProvisionStatus, CoreError> {
        Ok(inspect_provision_status(&self.repo_root, &self.layout)?)
    }

    pub fn install_host_prerequisites(
        &self,
        missing_packages: &[String],
        explicit_privilege_approval: bool,
    ) -> Result<serde_json::Value, CoreError> {
        let packages = if missing_packages.is_empty() {
            self.inspect_provision()?.missing_packages
        } else {
            missing_packages.to_vec()
        };
        Ok(install_missing_host_prerequisites(
            &packages,
            &self.layout.workspace_root.join("cache").join("packages"),
            explicit_privilege_approval,
        )?)
    }

    /// Authoritative 8-step Rust orchestration for permitted Python external service operations.
    #[allow(clippy::too_many_arguments)]
    pub fn invoke_external_service(
        &mut self,
        bridge: &dyn ExternalAdapterBridge,
        service: &str,
        operation: &str,
        idempotent: bool,
        mut payload: serde_json::Value,
        timeout: Duration,
        max_retries: usize,
    ) -> Result<ExternalAdapterResponse, CoreError> {
        let env_name = payload
            .get("environment")
            .and_then(|v| v.as_str())
            .unwrap_or("prod")
            .to_string();

        // Enforce account scoping & prevent cross-account substitution inside Rust core
        let requested_email = payload
            .get("account_email")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let requested_sub = payload
            .get("account_sub")
            .or_else(|| payload.get("provider_sub"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if let Some(email) = requested_email.as_deref() {
            if email.eq_ignore_ascii_case("default") {
                return Err(DriveControlError::PolicyViolation(
                    "Anonymous 'default' account identifier is forbidden.".to_string(),
                )
                .into());
            }
        }

        let requires_account_match = matches!(service, "google_drive")
            || (service == "google_colab" && operation != "authenticate")
            || (service == "google_oauth" && matches!(operation, "refresh" | "revoke"));

        if requires_account_match && (requested_email.is_some() || requested_sub.is_some()) {
            let (active_email, active_sub) = self.drive_store.require_active_identity(
                &env_name,
                requested_email.as_deref(),
                requested_sub.as_deref(),
            )?;
            let backend_is_adc = self
                .drive_store
                .account_status(&env_name)
                .ok()
                .map(|a| a.credential_store_backend == "gcloud_adc")
                .unwrap_or(false);
            if let Some(obj) = payload.as_object_mut() {
                obj.entry("account_email".to_string())
                    .or_insert_with(|| serde_json::Value::String(active_email));
                if let Some(sub) = active_sub {
                    obj.entry("account_sub".to_string())
                        .or_insert_with(|| serde_json::Value::String(sub));
                }
                if backend_is_adc
                    && matches!(service, "google_colab" | "google_drive" | "google_oauth")
                    && !(service == "google_oauth" && operation == "authenticate")
                {
                    obj.entry("auth_mode".to_string())
                        .or_insert_with(|| serde_json::Value::String("adc".to_string()));
                }
            }
        } else if let Ok(acct) = self.drive_store.account_status(&env_name) {
            if acct.connected {
                let backend_is_adc = acct.credential_store_backend == "gcloud_adc";
                if let Some(obj) = payload.as_object_mut() {
                    if !obj.contains_key("account_email") {
                        if let Some(email) = acct.account_email {
                            obj.insert(
                                "account_email".to_string(),
                                serde_json::Value::String(email),
                            );
                        }
                    }
                    if !obj.contains_key("account_sub") {
                        if let Some(sub) = acct.provider_sub {
                            obj.insert("account_sub".to_string(), serde_json::Value::String(sub));
                        }
                    }
                    if backend_is_adc
                        && matches!(service, "google_colab" | "google_drive" | "google_oauth")
                        && !(service == "google_oauth" && operation == "authenticate")
                    {
                        obj.entry("auth_mode".to_string())
                            .or_insert_with(|| serde_json::Value::String("adc".to_string()));
                    }
                }
            }
        }

        // 1-2. Validate service boundary, secrets, and storage budget on uploads/sync
        if service == "google_drive" && operation == "sync_bidirectional" {
            let budget = self.storage_status();
            if !budget.staging_allowed {
                return Err(CoreError::Storage(StorageError::BudgetExceeded {
                    used_bytes: budget.used_cache_bytes,
                    requested_bytes: 0,
                    limit_bytes: budget.budget_bytes,
                }));
            }
            if let Some(obj) = payload.as_object_mut() {
                if !obj.contains_key("prior_sync_entries") {
                    let entries = match obj.get("account_email").and_then(|v| v.as_str()) {
                        Some(email) => self
                            .drive_store
                            .list_sync_entries_for_account(&env_name, email)
                            .unwrap_or_default(),
                        None => self
                            .drive_store
                            .list_sync_entries(&env_name)
                            .unwrap_or_default(),
                    };
                    if let Ok(val) = serde_json::to_value(entries) {
                        obj.insert("prior_sync_entries".to_string(), val);
                    }
                }
            }
        }

        // 3-6. Execute Python external adapter with Rust retry control & response validation
        let result = invoke_with_rust_retry_policy(
            bridge,
            service,
            operation,
            idempotent,
            payload,
            timeout,
            max_retries,
        );

        // 7-8. Update SQLite state and log secret-redacted activity events; propagate DB errors cleanly
        let resp = match result {
            Ok(resp) => resp,
            Err(err) => {
                let _ = record_activity_event(
                    &self.state_conn,
                    &self.active_session.session_id,
                    "error",
                    "external-adapter",
                    "external_service_failed",
                    &format!("External service `{service}.{operation}` failed: {err}"),
                    &serde_json::json!({ "service": service, "operation": operation }),
                );
                return Err(err.into());
            }
        };

        let resp_env = resp
            .data
            .get("environment")
            .and_then(|v| v.as_str())
            .unwrap_or(&env_name);

        if service == "google_oauth" && matches!(operation, "authenticate" | "refresh") {
            if let Some(email) = resp.data.get("account_email").and_then(|v| v.as_str()) {
                let scopes: Vec<String> = resp
                    .data
                    .get("scopes")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_else(|| {
                        vec!["https://www.googleapis.com/auth/drive.file".to_string()]
                    });
                let provider_sub = resp.data.get("provider_sub").and_then(|v| v.as_str());
                let email_verified = resp
                    .data
                    .get("email_verified")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let expires_at = resp.data.get("expires_at").and_then(|v| v.as_str());
                let has_refresh = resp
                    .data
                    .get("has_refresh_token")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let backend = resp
                    .data
                    .get("credential_store_backend")
                    .and_then(|v| v.as_str())
                    .unwrap_or("secure_store");
                self.drive_store.auth_complete_with_identity(
                    resp_env,
                    None,
                    email,
                    provider_sub,
                    email_verified,
                    resp.data.get("display_name").and_then(|v| v.as_str()),
                    &scopes,
                    expires_at,
                    has_refresh,
                    backend,
                )?;
            }
        } else if service == "google_oauth" && operation == "revoke" {
            self.drive_store.revoke_access(
                resp_env,
                resp.data.get("account_email").and_then(|v| v.as_str()),
            )?;
        } else if service == "google_drive" && operation == "open_picker" {
            if let Some(fid) = resp.data.get("folder_id").and_then(|v| v.as_str()) {
                let fname = resp
                    .data
                    .get("folder_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Cuprum");
                let furl = resp
                    .data
                    .get("folder_url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                self.drive_store.select_folder(
                    resp_env,
                    resp.data.get("account_email").and_then(|v| v.as_str()),
                    fid,
                    fname,
                    furl,
                    "picker",
                )?;
            }
        } else if service == "google_drive" && operation == "validate_folder" {
            if let Some(fid) = resp.data.get("folder_id").and_then(|v| v.as_str()) {
                let acct = resp.data.get("account_email").and_then(|v| v.as_str());
                let fname = resp
                    .data
                    .get("folder_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Cuprum");
                let furl = resp
                    .data
                    .get("folder_url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                self.drive_store
                    .select_folder(resp_env, acct, fid, fname, furl, "manual_url")?;
                self.drive_store.validate_folder(
                    resp_env,
                    acct,
                    fid,
                    resp.data
                        .get("can_read")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    resp.data
                        .get("can_create")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    resp.data
                        .get("can_update")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    resp.data
                        .get("can_delete")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    resp.data
                        .get("trashed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                )?;
                if let Some(root_id) = resp.data.get("cuprum_root_id").and_then(|v| v.as_str()) {
                    let subfolders: HashMap<String, String> = resp
                        .data
                        .get("subfolders")
                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                        .unwrap_or_default();
                    if !subfolders.is_empty() {
                        self.drive_store.initialize_folder(
                            resp_env,
                            acct,
                            fid,
                            root_id,
                            &subfolders,
                            resp.data
                                .get("sync_projects")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                            resp.data
                                .get("sync_results")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                        )?;
                    }
                }
            }
        } else if service == "google_drive"
            && matches!(operation, "initialize_folder" | "ensure_cuprum_folder")
        {
            if let Some(fid) = resp.data.get("folder_id").and_then(|v| v.as_str()) {
                let acct = resp.data.get("account_email").and_then(|v| v.as_str());
                if operation == "ensure_cuprum_folder" {
                    let fname = resp
                        .data
                        .get("folder_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("CUPRUM");
                    let furl = resp
                        .data
                        .get("folder_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let sel_method = resp
                        .data
                        .get("selection_method")
                        .and_then(|v| v.as_str())
                        .unwrap_or("app_created");
                    self.drive_store
                        .select_folder(resp_env, acct, fid, fname, furl, sel_method)?;
                    self.drive_store.validate_folder(
                        resp_env,
                        acct,
                        fid,
                        resp.data
                            .get("can_read")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true),
                        resp.data
                            .get("can_create")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true),
                        resp.data
                            .get("can_update")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true),
                        resp.data
                            .get("can_delete")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        resp.data
                            .get("trashed")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    )?;
                }
                if let Some(root_id) = resp.data.get("cuprum_root_id").and_then(|v| v.as_str()) {
                    let subfolders: HashMap<String, String> = resp
                        .data
                        .get("subfolders")
                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                        .unwrap_or_default();
                    self.drive_store.initialize_folder(
                        resp_env,
                        acct,
                        fid,
                        root_id,
                        &subfolders,
                        resp.data
                            .get("sync_projects")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        resp.data
                            .get("sync_results")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    )?;
                }
            }
        } else if service == "google_drive" && operation == "sync_bidirectional" {
            let uploaded = resp
                .data
                .get("uploaded_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let downloaded = resp
                .data
                .get("downloaded_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let conflicts: Vec<IncomingConflictInput> = resp
                .data
                .get("conflicts")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            self.drive_store.record_sync_run(
                resp_env,
                resp.data.get("account_email").and_then(|v| v.as_str()),
                "bidirectional",
                resp.data.get("folder_id").and_then(|v| v.as_str()),
                uploaded,
                downloaded,
                0,
                0,
                if conflicts.is_empty() {
                    "completed"
                } else {
                    "completed_with_conflicts"
                },
                None,
                &conflicts,
                false,
            )?;
            if let Some(entries_val) = resp.data.get("sync_entries").and_then(|v| v.as_array()) {
                let acct = resp
                    .data
                    .get("account_email")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                for entry_v in entries_val {
                    if let Some(logical_path) = entry_v.get("logical_path").and_then(|v| v.as_str())
                    {
                        self.drive_store.upsert_sync_entry(&DriveSyncEntryRecord {
                            environment: resp_env.to_string(),
                            account_email: acct.to_string(),
                            logical_path: logical_path.to_string(),
                            drive_file_id: entry_v
                                .get("drive_file_id")
                                .and_then(|v| v.as_str())
                                .map(ToString::to_string),
                            parent_folder_id: entry_v
                                .get("parent_folder_id")
                                .and_then(|v| v.as_str())
                                .map(ToString::to_string),
                            local_sha256: entry_v
                                .get("local_sha256")
                                .and_then(|v| v.as_str())
                                .map(ToString::to_string),
                            remote_sha256: entry_v
                                .get("remote_sha256")
                                .and_then(|v| v.as_str())
                                .map(ToString::to_string),
                            local_mtime: entry_v
                                .get("local_mtime")
                                .and_then(|v| v.as_str())
                                .map(ToString::to_string),
                            remote_mtime: entry_v
                                .get("remote_mtime")
                                .and_then(|v| v.as_str())
                                .map(ToString::to_string),
                            last_sync_at: entry_v
                                .get("last_sync_at")
                                .and_then(|v| v.as_str())
                                .map(ToString::to_string),
                            sync_status: entry_v
                                .get("sync_status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("in_sync")
                                .to_string(),
                            file_version: entry_v
                                .get("file_version")
                                .and_then(|v| v.as_str())
                                .unwrap_or("1.0.0")
                                .to_string(),
                        })?;
                    }
                }
            }
        } else if service == "google_colab" {
            match operation {
                "discover_capabilities" => {
                    if resp
                        .data
                        .get("cli_available")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        self.colab_caps.cpu_available = resp
                            .data
                            .get("cpu_available")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true);
                    }
                }
                "authenticate" => {
                    let ok = resp
                        .data
                        .get("authenticated")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if ok {
                        let email_verified = resp
                            .data
                            .get("email_verified")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let provider_sub = resp
                            .data
                            .get("provider_sub")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let email = resp
                            .data
                            .get("account_email")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        if let (Some(email), Some(sub)) = (email, provider_sub) {
                            if email_verified {
                                let scopes: Vec<String> = resp
                                    .data
                                    .get("scopes")
                                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                                    .unwrap_or_else(|| {
                                        vec!["https://www.googleapis.com/auth/colaboratory"
                                            .to_string()]
                                    });
                                let backend = resp
                                    .data
                                    .get("credential_store_backend")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("gcloud_adc");
                                self.drive_store.auth_complete_with_identity(
                                    resp_env,
                                    None,
                                    email,
                                    Some(sub),
                                    true,
                                    resp.data.get("display_name").and_then(|v| v.as_str()),
                                    &scopes,
                                    resp.data.get("expires_at").and_then(|v| v.as_str()),
                                    true,
                                    backend,
                                )?;
                            }
                        }
                    }
                    self.colab_caps.authenticated = ok;
                    self.colab_caps.cpu_available = ok;
                }
                "list_sessions" => {
                    if let Some(arr) = resp.data.get("sessions").and_then(|v| v.as_array()) {
                        self.colab_caps.session_active = !arr.is_empty();
                        if !arr.is_empty() {
                            self.colab_caps.authenticated = true;
                            self.colab_caps.cpu_available = true;
                        }
                        self.colab_caps.gpu_available = arr.iter().any(|s| {
                            s.get("accelerator")
                                .and_then(|a| a.as_str())
                                .is_some_and(|a| a.eq_ignore_ascii_case("gpu"))
                        });
                        self.colab_caps.tpu_available = arr.iter().any(|s| {
                            s.get("accelerator")
                                .and_then(|a| a.as_str())
                                .is_some_and(|a| a.eq_ignore_ascii_case("tpu"))
                        });
                        self.colab_caps.gpu_model = arr
                            .iter()
                            .find_map(|s| s.get("gpu_model").and_then(|v| v.as_str()))
                            .map(ToString::to_string);
                    }
                }
                "create_session" => {
                    if let Some(sess) = resp.data.get("session") {
                        self.colab_caps.authenticated = true;
                        self.colab_caps.session_active = true;
                        self.colab_caps.cpu_available = true;
                        let accel = sess
                            .get("accelerator")
                            .and_then(|v| v.as_str())
                            .unwrap_or("cpu");
                        self.colab_caps.gpu_available = accel.eq_ignore_ascii_case("gpu");
                        self.colab_caps.tpu_available = accel.eq_ignore_ascii_case("tpu");
                        self.colab_caps.gpu_model = sess
                            .get("gpu_model")
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string);
                    }
                }
                "stop_session" => {
                    self.colab_caps.session_active = false;
                }
                _ => {}
            }
        }

        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "external-adapter",
            "external_service_succeeded",
            &format!("External service `{service}.{operation}` completed cleanly"),
            &serde_json::json!({ "service": service, "operation": operation }),
        );

        Ok(resp)
    }

    pub fn library_catalog(&self) -> Result<ToolCatalog, CoreError> {
        if let Some(cat) = &self.tool_catalog {
            return Ok(cat.clone());
        }
        if let Ok(cat) = ToolCatalog::load_from_repo_root(&self.repo_root) {
            return Ok(cat);
        }
        Ok(ToolCatalog::load_from_repo_root(
            &self.layout.workspace_root,
        )?)
    }

    pub fn app_version_info(&self) -> serde_json::Value {
        let host = self.host_target_spec();
        let install_yaml = self.layout.workspace_root.join("config/installation.yaml");
        serde_json::json!({
            "application": "cuprum",
            "version": env!("CARGO_PKG_VERSION"),
            "protocol_version": "1.0",
            "schema_version": self.migration_report.current_version,
            "platform": host.distro_id.as_str(),
            "distro_family": host.distro_family,
            "libc_kind": host.libc_kind,
            "support_tier": host.support_tier,
            "os_release": self.active_session.os_release,
            "debian_release": host.debian_release,
            "architecture": host.architecture,
            "installation_yaml_present": install_yaml.exists(),
            "release_repository": "https://github.com/callmetechnophile/cuprum",
            "application_update_policy": "notify_only",
            "tool_update_policy": "user_authorized",
            "tool_discovery_interval_days": DEFAULT_DISCOVERY_INTERVAL_HOURS / 24,
        })
    }

    pub fn installation_status_summary(&self) -> serde_json::Value {
        let install_yaml = self.layout.workspace_root.join("config/installation.yaml");
        let schedule = self.update_schedule_status().ok();
        let notifications = self.startup_update_report().ok();
        let host = self.host_diagnostics();
        serde_json::json!({
            "application": self.app_version_info(),
            "session_id": self.active_session.session_id,
            "tools_loaded": self.registry.sqlite_tool_count().unwrap_or(0),
            "workspace": self.layout,
            "installation_yaml_path": install_yaml,
            "installation_yaml_present": install_yaml.exists(),
            "podman_available": host.podman_available,
            "buildah_available": host.buildah_available,
            "storage_budget": self.storage_status(),
            "queue_status": self.queue_status(),
            "observability": self.observability_summary().ok(),
            "tool_discovery_schedule": schedule,
            "tool_update_notifications": notifications,
        })
    }

    fn resolved_target_arch(&self) -> environment_engine::CanonicalArch {
        let rep = self.architecture_report(false);
        environment_engine::CanonicalArch::parse(&rep.canonical_target)
    }

    fn host_target_spec(&self) -> HostTargetSpec {
        let rep = self.architecture_report(false);
        let plat = self.linux_platform_report();
        HostTargetSpec::from_platform_reports(&rep, &plat)
    }

    pub fn library_list(&self) -> Result<Vec<CatalogToolRecord>, CoreError> {
        Ok(self.library_catalog()?.tools)
    }

    pub fn library_search(&self, query: &str) -> Result<Vec<CatalogToolRecord>, CoreError> {
        let cat = self.library_catalog()?;
        Ok(cat.search(query).into_iter().cloned().collect())
    }

    pub fn library_categories(&self) -> Result<Vec<CategoryEntry>, CoreError> {
        Ok(self.library_catalog()?.categories)
    }

    pub fn library_inspect(&self, tool_id: &str) -> Result<ToolInspection, CoreError> {
        let cat = self.library_catalog()?;
        let tool = cat.get_tool(tool_id)?.clone();
        let host = self.host_target_spec();
        let local_images = self.containers.inspect_local_images().unwrap_or_default();
        let status = inspect_tool_status(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &local_images,
            &host,
            tool_id,
        )?;
        let vstate = get_version_state(&self.state_conn, tool_id).ok().flatten();
        Ok(ToolInspection {
            tool,
            installed_version: status.installed_version,
            install_state: status.install_state,
            container_digest: status.container_digest,
            latest_available_version: status.latest_available_version,
            last_checked_at: vstate.as_ref().and_then(|s| s.last_checked_at.clone()),
            last_successful_check_at: vstate
                .as_ref()
                .and_then(|s| s.last_successful_check_at.clone()),
            update_available: status.update_available,
            check_status: vstate
                .as_ref()
                .map(|s| s.check_status.clone())
                .unwrap_or_else(|| "never_checked".to_string()),
            release_url: vstate.and_then(|s| s.release_url),
            compatibility_ok: status.compatible,
            compatibility_reasons: status.compatibility_reasons,
            resolved_dependencies: status.dependencies,
        })
    }

    pub fn library_tool_install(
        &mut self,
        tool_id: &str,
        requested_version: Option<&str>,
        confirmed: bool,
        project_assoc: Option<&str>,
    ) -> Result<ToolStatusSummary, CoreError> {
        self.library_tool_install_with_options(
            tool_id,
            requested_version,
            confirmed,
            project_assoc,
            None,
            false,
        )
    }

    pub fn library_tool_install_with_options(
        &mut self,
        tool_id: &str,
        requested_version: Option<&str>,
        confirmed: bool,
        project_assoc: Option<&str>,
        edition: Option<&str>,
        has_license: bool,
    ) -> Result<ToolStatusSummary, CoreError> {
        let budget = self.storage.evaluate();
        if !budget.staging_allowed {
            return Err(CoreError::Storage(
                storage_manager::StorageError::BudgetExceeded {
                    used_bytes: budget.used_cache_bytes,
                    requested_bytes: 0,
                    limit_bytes: budget.budget_bytes,
                },
            ));
        }
        let cat = self.library_catalog()?;
        let host = self.host_target_spec();
        let mut provisioner = LiveContainerProvisioner {
            containers: &mut self.containers,
            repo_root: &self.repo_root,
        };
        let summary = install_tool_with_options(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &mut provisioner,
            &host,
            tool_id,
            requested_version,
            confirmed,
            project_assoc,
            edition,
            has_license,
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "tool-library",
            "tool_install_checked",
            &format!("Tool `{tool_id}` action: {:?}", summary.action),
            &serde_json::to_value(&summary).unwrap_or(serde_json::Value::Null),
        );
        Ok(summary)
    }

    pub fn library_tool_uninstall(
        &mut self,
        tool_id: &str,
        confirmed: bool,
        force: bool,
        remove_image: bool,
    ) -> Result<tool_library::ToolUninstallOutcome, CoreError> {
        let cat = self.library_catalog()?;
        let mut provisioner = LiveContainerProvisioner {
            containers: &mut self.containers,
            repo_root: &self.repo_root,
        };
        let outcome = tool_library::uninstall_tool(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &mut provisioner,
            tool_id,
            confirmed,
            force,
            remove_image,
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            if outcome.executed { "info" } else { "warning" },
            "tool-library",
            if outcome.executed {
                "tool_uninstalled"
            } else {
                "tool_uninstall_previewed"
            },
            &outcome.message,
            &serde_json::to_value(&outcome).unwrap_or(serde_json::Value::Null),
        );
        Ok(outcome)
    }

    pub fn library_tool_rollback(
        &mut self,
        tool_id: &str,
        confirmed: bool,
    ) -> Result<tool_library::ToolRollbackOutcome, CoreError> {
        let cat = self.library_catalog()?;
        let host = self.host_target_spec();
        let mut provisioner = LiveContainerProvisioner {
            containers: &mut self.containers,
            repo_root: &self.repo_root,
        };
        let outcome = tool_library::rollback_tool(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &mut provisioner,
            &host,
            tool_id,
            confirmed,
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            if outcome.executed { "info" } else { "warning" },
            "tool-library",
            if outcome.executed {
                "tool_rolled_back"
            } else {
                "tool_rollback_previewed"
            },
            &outcome.message,
            &serde_json::to_value(&outcome).unwrap_or(serde_json::Value::Null),
        );
        Ok(outcome)
    }

    pub fn library_tool_list(&self) -> Result<Vec<InstalledToolRow>, CoreError> {
        Ok(list_installed_tools(&self.state_conn)?)
    }

    pub fn get_installed_tool_row(
        &self,
        tool_id: &str,
    ) -> Result<Option<InstalledToolRow>, CoreError> {
        Ok(tool_library::get_installed_tool(&self.state_conn, tool_id)?)
    }

    pub fn library_tool_status(&self, tool_id: &str) -> Result<ToolStatusSummary, CoreError> {
        let cat = self.library_catalog()?;
        let host = self.host_target_spec();
        let local_images = self.containers.inspect_local_images().unwrap_or_default();
        Ok(inspect_tool_status(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &local_images,
            &host,
            tool_id,
        )?)
    }

    pub fn update_check_with_transport<T: UpstreamTransport>(
        &self,
        transport: &T,
        tool_id: Option<&str>,
        trigger: &str,
        timeout_secs: u64,
    ) -> Result<DiscoveryCycleReport, CoreError> {
        let cat = self.library_catalog()?;
        let specs = match tool_id {
            Some(tid) => vec![cat.source_spec(tid)?],
            None => cat.all_source_specs(),
        };
        let state_dir = &self.layout.metadata_root;
        let report = run_discovery_cycle(
            &self.state_conn,
            state_dir,
            transport,
            &specs,
            trigger,
            CheckOptions {
                timeout_secs,
                max_retries: 2,
            },
        )?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            "info",
            "version-discovery-engine",
            "discovery_cycle_completed",
            &format!(
                "Version discovery `{}` checked {} tool(s): {} updates found, {} failure(s).",
                trigger, report.tools_checked, report.updates_found, report.failures
            ),
            &serde_json::json!({
                "run_id": report.run_id,
                "tools_checked": report.tools_checked,
                "updates_found": report.updates_found,
                "failures": report.failures,
                "metadata_only": true,
                "installation_changed": false,
            }),
        );
        Ok(report)
    }

    pub fn update_check(
        &self,
        tool_id: Option<&str>,
        trigger: &str,
        timeout_secs: u64,
    ) -> Result<DiscoveryCycleReport, CoreError> {
        let transport = LiveUpstreamTransport;
        self.update_check_with_transport(&transport, tool_id, trigger, timeout_secs)
    }

    pub fn update_list(&self, exclude_tools: &[String]) -> Result<UpdatePlan, CoreError> {
        let cat = self.library_catalog()?;
        let host = self.host_target_spec();
        Ok(list_available_updates(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &host,
            exclude_tools,
        )?)
    }

    pub fn update_inspect(&self, tool_id: &str) -> Result<Option<UpdateCandidate>, CoreError> {
        let cat = self.library_catalog()?;
        let host = self.host_target_spec();
        Ok(inspect_single_tool_update(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &host,
            tool_id,
        )?)
    }

    pub fn update_execute_tool(
        &mut self,
        tool_id: &str,
        confirmed: bool,
    ) -> Result<UpdateExecutionReport, CoreError> {
        let cat = self.library_catalog()?;
        let host = self.host_target_spec();
        let mut provisioner = LiveContainerProvisioner {
            containers: &mut self.containers,
            repo_root: &self.repo_root,
        };
        let rep = execute_tool_update(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &mut provisioner,
            &host,
            tool_id,
            confirmed,
        )?;
        self.sync_update_report_versions(&rep);
        Ok(rep)
    }

    fn sync_update_report_versions(&self, rep: &UpdateExecutionReport) {
        if rep.executed {
            let _ = record_activity_event(
                &self.state_conn,
                &self.active_session.session_id,
                if rep.failed_count > 0 {
                    "warning"
                } else {
                    "info"
                },
                "tool-library",
                "tool_update_batch_completed",
                &format!(
                    "Update `{}` completed: {} succeeded, {} failed, {} skipped/ineligible.",
                    rep.plan.scope, rep.succeeded_count, rep.failed_count, rep.plan.total_excluded
                ),
                &serde_json::json!({
                    "scope": rep.plan.scope,
                    "succeeded_count": rep.succeeded_count,
                    "failed_count": rep.failed_count,
                    "excluded_count": rep.plan.total_excluded,
                    "tool_ids": rep.results.iter().map(|r| r.tool_id.as_str()).collect::<Vec<_>>(),
                }),
            );
        }
    }

    pub fn update_execute_all(
        &mut self,
        exclude_tools: &[String],
        selected_tools: Option<&[String]>,
        confirmed: bool,
    ) -> Result<UpdateExecutionReport, CoreError> {
        let cat = self.library_catalog()?;
        let host = self.host_target_spec();
        let mut provisioner = LiveContainerProvisioner {
            containers: &mut self.containers,
            repo_root: &self.repo_root,
        };
        let rep = execute_update_all(
            &self.state_conn,
            &cat,
            Some(&self.registry),
            &mut provisioner,
            &host,
            exclude_tools,
            selected_tools,
            confirmed,
        )?;
        self.sync_update_report_versions(&rep);
        Ok(rep)
    }

    pub fn schema_status(&self) -> Result<serde_json::Value, CoreError> {
        inspect_repo_schema_status(&self.repo_root)
    }

    pub fn schema_sync(&self, check_only: bool) -> Result<serde_json::Value, CoreError> {
        let res = run_repo_schema_sync(&self.repo_root, check_only)?;
        let _ = record_activity_event(
            &self.state_conn,
            &self.active_session.session_id,
            if res["synced"].as_bool() == Some(true) {
                "info"
            } else {
                "warning"
            },
            "schema-automation",
            if check_only {
                "schema_sync_checked"
            } else {
                "schema_sync_applied"
            },
            &format!(
                "Schema sync ({}) completed: synced={}",
                if check_only { "check" } else { "apply" },
                res["synced"].as_bool().unwrap_or(false)
            ),
            &res,
        );
        Ok(res)
    }

    pub fn update_history(&self, limit: usize) -> Result<Vec<ToolUpdateHistoryRow>, CoreError> {
        Ok(list_update_history(&self.state_conn, limit)?)
    }

    pub fn update_schedule_status(&self) -> Result<ScheduleStatus, CoreError> {
        Ok(evaluate_schedule(
            &self.state_conn,
            jiff::Timestamp::now(),
            DEFAULT_DISCOVERY_INTERVAL_HOURS,
        )
        .map_err(DiscoverySchedulerError::from)?)
    }

    pub fn startup_update_report(&self) -> Result<StartupUpdateReport, CoreError> {
        let cat = self.library_catalog()?;
        let host = self.host_target_spec();
        Ok(build_startup_update_report(
            &self.state_conn,
            &cat,
            &host,
            jiff::Timestamp::now(),
        )?)
    }

    pub fn defer_update(&self, tool_id: &str, until_iso: &str) -> Result<(), CoreError> {
        Ok(defer_tool_update(&self.state_conn, tool_id, until_iso)?)
    }

    pub fn ignore_update_version(&self, tool_id: &str, version: &str) -> Result<(), CoreError> {
        Ok(ignore_tool_version(&self.state_conn, tool_id, version)?)
    }
}

pub fn inspect_repo_schema_status(repo_root: &Path) -> Result<serde_json::Value, CoreError> {
    let schema_path = repo_root
        .join("registry")
        .join("schema")
        .join("tool-pod-spec.schema.json");
    let live_schema_sha256 = compute_sha256_file(&schema_path)?;
    let manifests = ToolCatalog::load_pod_manifests(repo_root)?;
    let schema_matches_manifest = manifests.schema_sha256 == live_schema_sha256;

    let mut drifted_containerfiles: Vec<String> = Vec::new();
    for (tid, entry) in &manifests.pods {
        let Some(cf_rel) = entry.containerfile_path.as_deref() else {
            continue;
        };
        let cf_path = repo_root.join(cf_rel);
        if !cf_path.is_file() {
            drifted_containerfiles.push(cf_rel.to_string());
            continue;
        }
        let labels = container_manager::parse_containerfile_schema_labels(&cf_path);
        if labels.schema_sha256.as_deref() != Some(live_schema_sha256.as_str()) {
            drifted_containerfiles.push(cf_rel.to_string());
            continue;
        }
        if cf_rel.contains("/tools/")
            && labels.pod_spec_sha256.as_deref() != Some(entry.pod_spec_sha256.as_str())
        {
            drifted_containerfiles.push(format!("{cf_rel} ({tid})"));
        }
    }
    drifted_containerfiles.sort();
    drifted_containerfiles.dedup();

    let sync_status_path = repo_root
        .join("registry")
        .join("reports")
        .join("schema-sync-status.json");
    let last_synced_at = std::fs::read_to_string(&sync_status_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| {
            v.get("synced_at")
                .and_then(|x| x.as_str())
                .map(String::from)
        });

    let in_sync = schema_matches_manifest && drifted_containerfiles.is_empty();
    Ok(serde_json::json!({
        "schema_path": schema_path.display().to_string(),
        "live_schema_sha256": live_schema_sha256,
        "manifest_schema_sha256": manifests.schema_sha256,
        "schema_matches_manifest": schema_matches_manifest,
        "total_tools": manifests.total_tools,
        "drifted_containerfiles": drifted_containerfiles,
        "pod_rebuild_required": !in_sync,
        "in_sync": in_sync,
        "last_synced_at": last_synced_at,
    }))
}

pub fn run_repo_schema_sync(
    repo_root: &Path,
    check_only: bool,
) -> Result<serde_json::Value, CoreError> {
    let script = repo_root
        .join("registry")
        .join("validation")
        .join("sync_schema_updates.py");
    if !script.is_file() {
        return Err(ContainerError::InvalidContainerfile(
            script.display().to_string(),
            "Missing sync_schema_updates.py script".to_string(),
        )
        .into());
    }
    let py = if Path::new("/opt/cuprum/venv/bin/python").is_file() {
        "/opt/cuprum/venv/bin/python"
    } else {
        "python3"
    };
    let flag = if check_only { "--check" } else { "--apply" };
    let res = container_manager::execute_command_with_timeout(
        py,
        &[script.display().to_string(), flag.to_string()],
        Some(repo_root),
        &[],
        std::time::Duration::from_secs(120),
    )?;
    let status = inspect_repo_schema_status(repo_root)?;
    let synced = res.exit_code == 0 && status["in_sync"].as_bool() == Some(true);
    Ok(serde_json::json!({
        "mode": if check_only { "check" } else { "apply" },
        "synced": synced,
        "exit_code": res.exit_code,
        "stdout": res.stdout.trim(),
        "stderr": res.stderr.trim(),
        "status": status,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use execution_policy::ExecutionEnvironment;
    use std::path::PathBuf;

    fn manifest_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json")
    }

    #[test]
    fn analyzes_requires_confirmation_and_schedules() {
        let mut engine = CuprumEngine::open(&manifest_path(), None, StorageUsage::default())
            .expect("open engine");

        let outcome = engine
            .analyze_and_route(
                &WorkloadMetadata {
                    tool_id: "ngspice".to_string(),
                    simulation_type: Some("transient".to_string()),
                    project_size_mb: Some(10.0),
                    input_file_size_mb: Some(2.0),
                    mesh_elements: None,
                    mesh_nodes: None,
                    timesteps: Some(1000),
                    iterations: None,
                    solver_type: Some("Gear".to_string()),
                    numerical_precision: Some("float64".to_string()),
                    parallel_workers: Some(2),
                    gpu_requested: false,
                    ..Default::default()
                },
                false,
            )
            .expect("analyze ngspice");

        assert!(outcome.routing.user_confirmation_required);
        assert!(!outcome.routing.execution_started);
        assert_eq!(
            outcome.routing.recommended_environment,
            Some(ExecutionEnvironment::Local)
        );

        let job = engine
            .confirm_and_schedule(&ExecutionConfirmation {
                job_id: outcome.routing.job_id,
                selected_environment: ExecutionEnvironment::Local,
                confirmed_by_user: true,
                allow_fallback: false,
            })
            .expect("confirm and schedule");
        assert_eq!(job.environment, ExecutionEnvironment::Local);
    }

    #[test]
    fn sqlite_migration_backs_up_existing_db_and_persists_session_and_provenance() {
        let tmp = std::env::temp_dir().join(format!("cuprum-mig-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).expect("create temp dir");
        let db_file = tmp.join("cuprum.sqlite");
        let state_file = tmp.join("cuprum_state.sqlite");

        // Pre-populate legacy SQLite file at version 0 so migration triggers pre-migration backup.
        {
            let conn = rusqlite::Connection::open(&state_file).expect("open legacy state");
            conn.execute_batch("CREATE TABLE legacy_note (id INTEGER PRIMARY KEY, note TEXT); INSERT INTO legacy_note VALUES (1, 'preserve_me');")
                .expect("seed legacy");
        }

        let mut engine =
            CuprumEngine::open(&manifest_path(), Some(&db_file), StorageUsage::default())
                .expect("open engine with migration");
        assert_eq!(engine.migration_report.previous_version, 0);
        assert_eq!(
            engine.migration_report.current_version,
            CURRENT_SCHEMA_VERSION
        );
        let backup_path = engine
            .migration_report
            .pre_migration_backup
            .clone()
            .expect("pre_migration_backup created");
        assert!(backup_path.exists());

        // Legacy table preserved
        let note: String = engine
            .state_conn
            .query_row("SELECT note FROM legacy_note WHERE id = 1", [], |r| {
                r.get(0)
            })
            .expect("legacy table preserved");
        assert_eq!(note, "preserve_me");

        // Secret redaction in activity events
        engine
            .record_event(
                "info",
                "test",
                "auth_check",
                "Bearer super_secret_token_abc",
                &serde_json::json!({"refresh_token": "raw_tok_123"}),
            )
            .expect("record event");
        let events = engine
            .list_events(Some(&engine.active_session.session_id), 20)
            .expect("list events");
        let auth_ev = events
            .iter()
            .find(|e| e.event_type == "auth_check")
            .expect("auth event present");
        assert!(!auth_ev.message.contains("super_secret_token_abc"));
        assert!(!auth_ev.payload_json.to_string().contains("raw_tok_123"));

        // Provenance persisted across restart
        let jid = Uuid::new_v4();
        let prov = ExecutionProvenance {
            job_id: jid.to_string(),
            tool_id: "ngspice".to_string(),
            execution_environment: "local".to_string(),
            container_image: Some("localhost/cuprum-icdesign:latest".to_string()),
            completed_at: jiff::Timestamp::now(),
            exit_code: 0,
            artifacts: vec![],
            measured_consumption: result_manager::MeasuredConsumption {
                peak_ram_mb: Some(128),
                elapsed_seconds: Some(1.5),
                output_bytes: Some(256),
                measured: true,
            },
            log_path: None,
        };
        engine
            .record_provenance(jid, prov)
            .expect("record provenance");
        drop(engine);

        let reopened =
            CuprumEngine::open(&manifest_path(), Some(&db_file), StorageUsage::default())
                .expect("reopen engine");
        let persisted = reopened
            .get_persistent_provenance(&jid.to_string())
            .expect("query provenance")
            .expect("provenance persisted in sqlite");
        assert_eq!(persisted.tool_id, "ngspice");
        assert_eq!(persisted.exit_code, 0);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn reuses_matching_local_image_digest_and_verifies_backup_restore_safety() {
        let tmp = std::env::temp_dir().join(format!("cuprum-bk-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).expect("create temp dir");
        let ws1 = tmp.join("ws1");
        let ws2 = tmp.join("ws2");
        let db_file = tmp.join("cuprum.sqlite");

        let mut engine =
            CuprumEngine::open(&manifest_path(), Some(&db_file), StorageUsage::default())
                .expect("open engine");
        let layout1 = WorkspaceLayoutConfig::from_root(&ws1);
        engine
            .set_workspace_layout(layout1.clone(), true)
            .expect("set ws1");

        // Record installed tool + local image digest and assert inspect_tool_readiness returns "reused"
        let ngspice = engine.get_tool("ngspice").unwrap().clone();
        let expected_ver = ngspice
            .version
            .pinned_version
            .clone()
            .or(ngspice.version.latest_stable.clone())
            .unwrap_or_else(|| "debian-trixie".to_string());
        let rec = ToolInstallationRecord {
            tool_id: "ngspice".to_string(),
            installed_version: Some(expected_ver),
            approved_version: None,
            container_image: "localhost/cuprum-icdesign:latest".to_string(),
            image_digest: Some("sha256:deadbeef".to_string()),
            dependencies: vec![],
            installation_source: None,
            install_state: "installed".to_string(),
            update_state: "up_to_date".to_string(),
            project_associations: vec![],
            verified_at: Some(jiff::Timestamp::now().to_string()),
            ..Default::default()
        };
        save_tool_installation(&engine.state_conn, &rec).expect("save install rec");
        let host_canonical = environment_engine::CanonicalArch::parse(std::env::consts::ARCH)
            .canonical_id()
            .to_string();
        let readiness = inspect_tool_readiness(
            &engine.state_conn,
            &engine.registry,
            "ngspice",
            &[container_manager::LocalImageInfo {
                image_name: "localhost/cuprum-icdesign:latest".to_string(),
                digest: Some("sha256:deadbeef".to_string()),
                size_bytes: Some(1024),
                architecture: Some(host_canonical),
                os: Some("linux".to_string()),
                ..Default::default()
            }],
            None,
        )
        .expect("inspect readiness");
        assert_eq!(readiness.action, "reused");
        assert!(readiness.verification_passed);

        // Clean shutdown creates verified backup archive
        let bk = engine
            .clean_shutdown(true)
            .expect("clean shutdown")
            .expect("backup created");
        assert!(bk.verified);
        let bk_path = PathBuf::from(&bk.archive_path);
        assert!(bk_path.exists());

        // Cross-device restore into ws2 with valid checksum succeeds
        let layout2 = WorkspaceLayoutConfig::from_root(&ws2);
        let restored = engine
            .restore_backup(&bk_path, Some(&bk.archive_sha256), layout2.clone())
            .expect("valid restore");
        assert_eq!(restored.status, "restored");
        assert!(ws2
            .join("metadata")
            .join("events")
            .join("session_events.json")
            .exists());

        // Wrong checksum fails
        let bad_sha = engine.restore_backup(&bk_path, Some("0000bad"), layout2.clone());
        assert!(matches!(
            bad_sha,
            Err(CoreError::Backup(BackupError::IntegrityMismatch { .. }))
        ));

        // Craft malicious tar.gz with ../escape and confirm traversal rejection
        let evil_tar = tmp.join("evil.tar.gz");
        {
            let f = std::fs::File::create(&evil_tar).unwrap();
            let enc = flate2::write::GzEncoder::new(f, flate2::Compression::default());
            let mut b = tar::Builder::new(enc);
            let mut hdr = tar::Header::new_gnu();
            let data = b"pwned";
            hdr.set_size(data.len() as u64);
            hdr.set_mode(0o644);
            let path_bytes = b"../escape.txt";
            let raw = hdr.as_mut_bytes();
            raw[..path_bytes.len()].copy_from_slice(path_bytes);
            hdr.set_cksum();
            b.append(&hdr, &data[..]).unwrap();
            b.into_inner().unwrap().finish().unwrap();
        }
        let evil_sha = crate::backup::compute_sha256_file(&evil_tar).unwrap();
        let evil_res = engine.restore_backup(&evil_tar, Some(&evil_sha), layout2);
        assert!(matches!(
            evil_res,
            Err(CoreError::Backup(BackupError::UnsafeArchiveEntry { .. }))
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    struct FlakyExternalBridge {
        attempts: std::sync::atomic::AtomicUsize,
        fail_first_retryable: bool,
        leak_secret: bool,
    }

    impl ExternalAdapterBridge for FlakyExternalBridge {
        fn invoke(
            &self,
            request: &ExternalAdapterRequest,
            _timeout: Duration,
        ) -> Result<ExternalAdapterResponse, ExternalAdapterError> {
            let n = self
                .attempts
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.fail_first_retryable && n == 0 {
                return Ok(ExternalAdapterResponse {
                    protocol_version: ADAPTER_PROTOCOL_VERSION.to_string(),
                    request_id: request.request_id.clone(),
                    status: "error".to_string(),
                    data: serde_json::json!({}),
                    error: Some(external_adapter::ExternalAdapterErrorBody {
                        code: "TRANSIENT_429".to_string(),
                        message: "rate limited".to_string(),
                        retryable: true,
                    }),
                });
            }
            let data = if self.leak_secret {
                serde_json::json!({"access_token": "secret-leak"})
            } else {
                serde_json::json!({"ok": true, "operation": request.operation})
            };
            Ok(ExternalAdapterResponse {
                protocol_version: ADAPTER_PROTOCOL_VERSION.to_string(),
                request_id: request.request_id.clone(),
                status: "success".to_string(),
                data,
                error: None,
            })
        }
    }

    #[test]
    fn rust_owns_projects_provision_and_strict_external_adapter_policy() {
        let tmp = std::env::temp_dir().join(format!("cuprum-strict-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_file = tmp.join("cuprum.sqlite");
        let ws = tmp.join("ws");

        let mut engine =
            CuprumEngine::open(&manifest_path(), Some(&db_file), StorageUsage::default()).unwrap();
        engine
            .set_workspace_layout(WorkspaceLayoutConfig::from_root(&ws), true)
            .unwrap();

        // 1. Project lifecycle in Rust SQLite (schema v3)
        let proj = engine
            .create_project("mosfet-tcad", "2D planar MOSFET", Some("devsim"))
            .expect("create project");
        assert!(proj.root_path.exists());
        assert_eq!(proj.associated_tools, vec!["devsim".to_string()]);
        let updated = engine
            .associate_project_tool("mosfet-tcad", "gmsh")
            .expect("associate gmsh");
        assert_eq!(
            updated.associated_tools,
            vec!["devsim".to_string(), "gmsh".to_string()]
        );
        assert_eq!(engine.list_projects().unwrap().len(), 1);

        // 2. Provisioning refuses ISO import & gates privileged APT install
        assert!(validate_rootfs_archive_for_wsl(Path::new("debian-13.iso")).is_err());
        assert!(install_missing_debian_packages(&["skopeo".into()], &tmp, false).is_err());
        let prov = engine.inspect_provision().expect("inspect provision");
        assert!(!prov.storage_conf_preview.is_empty());

        // 3. Disallowed local-system operation over external adapter boundary blocked
        let good_bridge = FlakyExternalBridge {
            attempts: std::sync::atomic::AtomicUsize::new(0),
            fail_first_retryable: false,
            leak_secret: false,
        };
        assert!(matches!(
            engine.invoke_external_service(
                &good_bridge,
                "podman",
                "run_container",
                false,
                serde_json::json!({}),
                Duration::from_secs(2),
                1
            ),
            Err(CoreError::ExternalAdapter(
                ExternalAdapterError::SecurityViolation(_)
            ))
        ));

        // 4. Idempotent operation retried by Rust & succeeds on attempt 2
        let retry_bridge = FlakyExternalBridge {
            attempts: std::sync::atomic::AtomicUsize::new(0),
            fail_first_retryable: true,
            leak_secret: false,
        };
        let res = engine
            .invoke_external_service(
                &retry_bridge,
                "google_drive",
                "list_files",
                true,
                serde_json::json!({}),
                Duration::from_secs(2),
                2,
            )
            .expect("idempotent retry succeeds");
        assert_eq!(res.status, "success");
        assert_eq!(
            retry_bridge
                .attempts
                .load(std::sync::atomic::Ordering::SeqCst),
            2
        );

        // 5. Non-idempotent Colab execution MUST NOT be retried blindly
        let non_idem_bridge = FlakyExternalBridge {
            attempts: std::sync::atomic::AtomicUsize::new(0),
            fail_first_retryable: true,
            leak_secret: false,
        };
        let err = engine.invoke_external_service(
            &non_idem_bridge,
            "google_colab",
            "execute_script",
            false,
            serde_json::json!({}),
            Duration::from_secs(2),
            3,
        );
        assert!(err.is_err());
        assert_eq!(
            non_idem_bridge
                .attempts
                .load(std::sync::atomic::Ordering::SeqCst),
            1
        );

        // 6. Response leaking secret is blocked
        let leaky_bridge = FlakyExternalBridge {
            attempts: std::sync::atomic::AtomicUsize::new(0),
            fail_first_retryable: false,
            leak_secret: true,
        };
        assert!(matches!(
            engine.invoke_external_service(
                &leaky_bridge,
                "google_oauth",
                "account_status",
                true,
                serde_json::json!({}),
                Duration::from_secs(2),
                1
            ),
            Err(CoreError::ExternalAdapter(
                ExternalAdapterError::SecurityViolation(_)
            ))
        ));

        // 7. Missing Python external adapter degrades gracefully without breaking local workload ops
        let missing_py = SubprocessPythonAdapter {
            repo_root: tmp.join("missing_repo"),
            python_bin: PathBuf::from("nonexistent_python"),
        };
        assert!(matches!(
            engine.invoke_external_service(
                &missing_py,
                "google_drive",
                "list_files",
                true,
                serde_json::json!({}),
                Duration::from_secs(1),
                1
            ),
            Err(CoreError::ExternalAdapter(
                ExternalAdapterError::Unavailable(_, _)
            ))
        ));
        assert!(engine.get_tool("devsim").is_ok());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn admin_config_validation_encryption_backup_recovery_and_lifecycle() {
        use security_manager::KeystorePolicy;
        let tmp = std::env::temp_dir().join(format!("cuprum-admin-cfg-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_file = tmp.join("registry").join("cuprum.sqlite");
        let mut engine =
            CuprumEngine::open(&manifest_path(), Some(&db_file), StorageUsage::default())
                .expect("open engine");
        let admin_paths = AdminStoragePaths::from_base_dir(tmp.join("admin_home"));
        let key_store =
            MasterKeyStore::open(tmp.join("keys"), "uid:2001", KeystorePolicy::InMemoryTest);
        engine.set_admin_storage(admin_paths.clone(), key_store.clone());

        assert_eq!(engine.registration_status()["registered"], false);

        // Date-of-birth calendar & future validation
        assert!(validate_date_of_birth("2025-02-29").is_err());
        assert!(validate_date_of_birth("2099-01-01").is_err());
        assert_eq!(validate_date_of_birth("2005-01-01").unwrap(), "2005-01-01");

        // Logo magic-byte signature validation & SVG/oversized rejection
        assert!(detect_verified_logo_format(b"<svg><script>alert(1)</script></svg>").is_err());
        assert!(detect_verified_logo_format(&vec![0x89; MAX_LOGO_UPLOAD_BYTES + 1]).is_err());
        let mut valid_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        valid_png.extend_from_slice(&[0, 0, 0, 13]);
        valid_png.extend_from_slice(b"IHDR");
        valid_png.extend_from_slice(&[0; 16]);
        let stored_logo = save_sanitized_profile_logo(&admin_paths, &valid_png).unwrap();
        assert_eq!(stored_logo.relative_path, "assets/profile/logo.png");
        assert!(stored_logo.absolute_path.exists());

        let enc_picker = key_store
            .encrypt_field("picker_api_key", b"AIzaSyEncryptedPickerTestKey001")
            .unwrap();
        let now = jiff::Timestamp::now().to_string();
        let mut cfg = AdminConfig {
            schema_version: ADMIN_SCHEMA_VERSION.to_string(),
            application: AdminApplicationMeta::default(),
            profile: AdminProfile {
                user_id: Uuid::new_v4().to_string(),
                full_name: "Ada Engineer".to_string(),
                username: "ada_eng".to_string(),
                email: "ada@example.com".to_string(),
                date_of_birth: Some("1995-06-15".to_string()),
                profile_logo: Some(stored_logo.relative_path.clone()),
            },
            appearance: Some(AdminAppearance::default()),
            authentication: AdminAuthentication {
                provider: "google".to_string(),
                provider_subject: "sub-ada-123".to_string(),
                account_email: "ada@example.com".to_string(),
                authentication_status: "verified".to_string(),
            },
            google: AdminGoogleConfig {
                oauth_client_id: "783686068776-test.apps.googleusercontent.com".to_string(),
                drive_api_enabled: true,
                picker_api_enabled: true,
                picker_project_number: Some("783686068776".to_string()),
                picker_api_key_reference: "credential-store://cuprum/google-picker".to_string(),
                encrypted_picker_api_key: Some(enc_picker),
                encrypted_google_api_key: None,
                drive_folder: AdminDriveFolder {
                    folder_id: "1AbCdEfGhIjKlMnOpQr".to_string(),
                    folder_name: "Cuprum Sync".to_string(),
                    folder_url: "https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOpQr"
                        .to_string(),
                    permissions: Some(AdminDrivePermissions {
                        can_read: true,
                        can_create: true,
                        can_update: true,
                        can_delete: false,
                    }),
                },
            },
            third_party_credentials: std::collections::BTreeMap::new(),
            storage: AdminStorageSection {
                local_configuration: true,
                local_config_path: Some(admin_paths.config_path.display().to_string()),
                drive_synchronization: true,
                synchronize_date_of_birth: false,
                synchronize_profile_logo: false,
                sync_status: "pending".to_string(),
                last_sync_at: None,
                drive_file_id: None,
                drive_file_sha256: None,
                last_sync_error: None,
            },
            registration: AdminRegistrationMeta {
                completed: true,
                created_at: now.clone(),
                last_updated: now,
            },
        };

        engine.save_admin_registration(cfg.clone()).unwrap();
        let disk_text = std::fs::read_to_string(&admin_paths.config_path).unwrap();
        assert!(!disk_text.contains("AIzaSyEncryptedPickerTestKey001"));
        assert!(!disk_text.contains("master_key"));

        // Privacy filter excludes DOB and profile_logo by default for Drive upload
        let drive_payload = build_drive_sync_payload(&cfg).unwrap();
        assert_eq!(drive_payload.profile.date_of_birth, None);
        assert_eq!(drive_payload.profile.profile_logo, None);
        assert!(drive_payload.google.encrypted_picker_api_key.is_some());

        // Email change triggers reverification_required
        cfg = engine
            .edit_admin_profile(
                Some("Ada Lovelace".to_string()),
                None,
                Some("ada.new@example.com".to_string()),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert_eq!(
            cfg.authentication.authentication_status,
            "reverification_required"
        );

        // Key rotation re-encrypts stored credentials & keeps plaintext recoverable
        let new_ref = engine.rotate_admin_master_key().unwrap();
        let rotated_cfg = load_admin_config(&admin_paths).unwrap();
        assert_eq!(
            rotated_cfg
                .google
                .encrypted_picker_api_key
                .as_ref()
                .unwrap()
                .key_reference,
            new_ref
        );
        let (dec_picker, _) = decrypt_admin_google_credentials(&key_store, &rotated_cfg).unwrap();
        assert_eq!(
            dec_picker.unwrap().as_bytes(),
            b"AIzaSyEncryptedPickerTestKey001"
        );

        // Corrupt admin.json & recover cleanly from backup
        std::fs::write(&admin_paths.config_path, b"{corrupted json!!!").unwrap();
        assert_eq!(engine.registration_status()["needs_repair"], true);
        let repaired = engine.repair_admin_registration().unwrap();
        assert_eq!(repaired.profile.username, "ada_eng");
        assert_eq!(engine.registration_status()["registered"], true);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sqlite_v8_persists_arch_metadata_and_restore_flags_cross_arch_mismatch() {
        let tmp = std::env::temp_dir().join(format!("cuprum-stage0-v8-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).expect("create temp dir");
        let ws1 = tmp.join("ws1");
        let target_ws = tmp.join("restored-ws");
        let reg_path = manifest_path();
        let db_path = tmp.join("state.sqlite");

        // Pre-seed v7 database and verify clean upgrade to v8 with architecture columns
        {
            let legacy = rusqlite::Connection::open(&db_path).expect("open pre-v8");
            legacy
                .execute_batch(
                    "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, description TEXT NOT NULL, applied_at TEXT NOT NULL);
                     INSERT INTO schema_migrations VALUES (7, 'legacy v7', '2026-12-14T00:00:00Z');
                     CREATE TABLE tool_installations (
                       tool_id TEXT PRIMARY KEY,
                       installed_version TEXT,
                       approved_version TEXT,
                       container_image TEXT NOT NULL,
                       image_digest TEXT,
                       dependencies_json TEXT NOT NULL DEFAULT '[]',
                       installation_source TEXT,
                       install_state TEXT NOT NULL,
                       update_state TEXT NOT NULL DEFAULT 'unknown',
                       project_associations_json TEXT NOT NULL DEFAULT '[]',
                       verified_at TEXT,
                       installed_edition TEXT
                     );",
                )
                .expect("seed v7");
        }

        let mut engine =
            CuprumEngine::open(&reg_path, Some(&db_path), StorageUsage::default()).expect("engine");
        assert_eq!(
            engine.migration_report.current_version,
            CURRENT_SCHEMA_VERSION
        );
        assert!(engine.migration_report.current_version >= 9);
        assert!(engine.active_session.os_release.is_some());
        assert!(engine.migration_report.pre_migration_backup.is_some());
        engine
            .set_workspace_layout(WorkspaceLayoutConfig::from_root(&ws1), true)
            .expect("set ws1");

        // Record a foreign-architecture installation and back up
        let foreign_arch = if matches!(
            environment_engine::CanonicalArch::parse(std::env::consts::ARCH),
            environment_engine::CanonicalArch::Amd64
        ) {
            "arm64"
        } else {
            "amd64"
        };
        tool_library::upsert_installed_tool(
            &engine.state_conn,
            &InstalledToolRow {
                tool_id: "yosys".to_string(),
                installed_version: Some("0.52".to_string()),
                approved_version: Some("0.52".to_string()),
                container_image: "localhost/cuprum-fpga:latest".to_string(),
                image_digest: Some("sha256:foreign".to_string()),
                dependencies: Vec::new(),
                installation_source: Some("apt".to_string()),
                install_state: "installed".to_string(),
                update_state: "up_to_date".to_string(),
                project_associations: Vec::new(),
                verified_at: Some(jiff::Timestamp::now().to_string()),
                installed_edition: None,
                host_architecture: Some(foreign_arch.to_string()),
                execution_architecture: Some(foreign_arch.to_string()),
                target_architecture: Some(foreign_arch.to_string()),
                package_architecture: Some(foreign_arch.to_string()),
                image_architecture: Some(foreign_arch.to_string()),
                build_target_triple: Some(format!("{foreign_arch}-linux-gnu")),
                host_distro_id: Some("debian".to_string()),
                host_distro_family: Some("debian".to_string()),
                host_libc: Some("glibc".to_string()),
                host_support_tier: Some("tier1_tested".to_string()),
                container_base_distro: Some("debian".to_string()),
                ..Default::default()
            },
        )
        .expect("upsert foreign row");

        let bk = engine.create_backup().expect("backup");
        let bk_path = PathBuf::from(&bk.archive_path);
        let target_layout = WorkspaceLayoutConfig::from_root(&target_ws);
        engine
            .restore_backup(&bk_path, Some(&bk.archive_sha256), target_layout)
            .expect("restore");

        let restored = tool_library::get_installed_tool(&engine.state_conn, "yosys")
            .unwrap()
            .unwrap();
        assert_eq!(restored.update_state, "rebuild_required_arch_mismatch");
        assert_eq!(restored.target_architecture.as_deref(), Some(foreign_arch));
        assert_eq!(restored.host_distro_id.as_deref(), Some("debian"));
        assert_eq!(restored.container_base_distro.as_deref(), Some("debian"));
        let events = engine.list_events(None, 20).expect("events");
        assert!(events
            .iter()
            .any(|e| e.event_type == "backup_architecture_mismatch"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn p0_sqlite_v10_migrates_legacy_tools_and_scrubs_synthetic_digests_without_data_loss() {
        let tmp = std::env::temp_dir().join(format!("cuprum-p0-v10-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).expect("create temp dir");
        let reg_path = manifest_path();
        let state_db = tmp.join("cuprum_state.sqlite");
        let reg_db = tmp.join("cuprum.sqlite");

        // Pre-seed a v9 state DB with synthetic `local-built` row AND legacy `cuprum.sqlite::installed_tools` row
        {
            let legacy_reg =
                RegistryStore::from_json_file(&reg_path, Some(&reg_db)).expect("seed legacy reg");
            legacy_reg
                .set_installed_version("ngspice", "44.2")
                .expect("seed installed_tools");
        }
        {
            let v9 = rusqlite::Connection::open(&state_db).expect("open state_db");
            v9.execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, description TEXT NOT NULL, applied_at TEXT NOT NULL);
                 INSERT INTO schema_migrations VALUES (9, 'legacy v9', '2026-12-15T00:00:00Z');
                 CREATE TABLE system_config (key TEXT PRIMARY KEY, value_json TEXT NOT NULL, updated_at TEXT NOT NULL);
                 CREATE TABLE sessions (session_id TEXT PRIMARY KEY, hostname TEXT NOT NULL, debian_release TEXT, architecture TEXT NOT NULL, timezone TEXT NOT NULL, account_email TEXT, started_at TEXT NOT NULL, ended_at TEXT, clean_shutdown INTEGER NOT NULL DEFAULT 0, os_release TEXT, host_debian_release TEXT);
                 CREATE TABLE activity_events (event_id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, level TEXT NOT NULL, component TEXT NOT NULL, event_type TEXT NOT NULL, message TEXT NOT NULL, payload_json TEXT NOT NULL DEFAULT '{}', created_at TEXT NOT NULL);
                 CREATE TABLE tool_installations (
                   tool_id TEXT PRIMARY KEY,
                   installed_version TEXT,
                   approved_version TEXT,
                   container_image TEXT NOT NULL,
                   image_digest TEXT,
                   dependencies_json TEXT NOT NULL DEFAULT '[]',
                   installation_source TEXT,
                   install_state TEXT NOT NULL,
                   update_state TEXT NOT NULL DEFAULT 'unknown',
                   project_associations_json TEXT NOT NULL DEFAULT '[]',
                   verified_at TEXT,
                   installed_edition TEXT,
                   host_architecture TEXT,
                   execution_architecture TEXT,
                   target_architecture TEXT,
                   package_architecture TEXT,
                   image_architecture TEXT,
                   build_target_triple TEXT,
                   host_distro_id TEXT,
                   host_distro_family TEXT,
                   host_libc TEXT,
                   host_support_tier TEXT,
                   container_base_distro TEXT
                 );
                 CREATE TABLE container_images (image_name TEXT PRIMARY KEY, tag TEXT NOT NULL, digest TEXT NOT NULL, podman_version TEXT, size_bytes INTEGER, built_at TEXT NOT NULL);
                 INSERT INTO tool_installations (tool_id, installed_version, container_image, image_digest, install_state)
                 VALUES ('yosys', '0.52', 'localhost/cuprum-fpga:latest', 'local-built', 'installed');",
            )
            .expect("seed v9 state");
        }

        let engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
            .expect("open v10");
        assert_eq!(
            engine.migration_report.current_version,
            CURRENT_SCHEMA_VERSION
        );
        assert!(engine.migration_report.applied_versions.contains(&10));
        assert!(engine.migration_report.applied_versions.contains(&11));

        // 1. Legacy v9 synthetic digest row is preserved with reconcile_needed = 1
        let yosys = tool_library::get_installed_tool(&engine.state_conn, "yosys")
            .unwrap()
            .unwrap();
        assert_eq!(yosys.installed_version.as_deref(), Some("0.52"));
        assert_eq!(yosys.image_digest, None);
        assert_eq!(yosys.install_state, "reconcile_needed");
        assert!(yosys.reconcile_needed);

        // 2. Legacy cuprum.sqlite::installed_tools row migrated into tool_installations as reconcile_needed
        let ngspice = tool_library::get_installed_tool(&engine.state_conn, "ngspice")
            .unwrap()
            .unwrap();
        assert_eq!(ngspice.installed_version.as_deref(), Some("44.2"));
        assert_eq!(ngspice.install_state, "reconcile_needed");
        assert!(ngspice.reconcile_needed);
        assert!(engine.migration_report.applied_versions.contains(&12));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn p1_7_observability_redacts_secrets_hashes_artifacts_and_prunes_safely() {
        let tmp = std::env::temp_dir().join(format!("cuprum-obs-{}", Uuid::new_v4()));
        let proj = tmp.join("project_outputs");
        std::fs::create_dir_all(&proj).unwrap();
        let art = proj.join("sim.vcd");
        std::fs::write(&art, b"$timescale 1ns $end\n").unwrap();
        let reg_db = tmp.join("cuprum.sqlite");
        let reg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");

        let mut engine =
            CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default()).unwrap();
        let job = engine
            .submit_queued_job(JobSubmission {
                tool_id: "iverilog".into(),
                os_user_id: "u1".into(),
                environment: ExecutionEnvironment::Local,
                priority: 5,
                depends_on: vec![],
                project_path: Some(proj.display().to_string()),
                command: vec!["iverilog".into(), "-V".into()],
                resource_request: JobResourceRequest::default(),
                max_retries: 1,
                idempotent: true,
            })
            .unwrap();
        let jid = job.job_id.to_string();
        record_execution_log(
            &engine.state_conn,
            &jid,
            "exec-1",
            "iverilog",
            "info",
            "stdout",
            "token Bearer ya29.SECRETTOKEN12345 and key AIzaSyFAKEKEY9876543210000000",
        )
        .unwrap();
        record_execution_log(
            &engine.state_conn,
            &jid,
            "exec-1",
            "iverilog",
            "info",
            "stdout",
            "second line clean output",
        )
        .unwrap();

        let (collected, total_bytes) =
            result_manager::collect_directory_artifacts(&proj, 32).unwrap();
        assert_eq!(collected.len(), 1);
        assert!(collected[0]
            .sha256
            .as_deref()
            .is_some_and(|h| h.len() == 64));
        assert_eq!(total_bytes, b"$timescale 1ns $end\n".len() as u64);

        let logs_val = engine.get_job_logs_and_traces(job.job_id, 50).unwrap();
        let logs = logs_val["logs"].as_array().unwrap();
        assert!(!logs.is_empty());
        let first_msg = logs[0]["message"].as_str().unwrap();
        assert!(!first_msg.contains("SECRETTOKEN"), "{first_msg}");
        assert!(!first_msg.contains("AIzaSy"), "{first_msg}");

        // Prune logs down to 1 -> must NOT touch user output file on disk
        let pruned = summarize_and_prune_observability(&engine.state_conn, 1, 1).unwrap();
        assert_eq!(pruned.total_logs, 1);
        assert!(
            art.exists(),
            "user output artifact must never be deleted by retention pruning"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn drive_adc_backend_propagates_auth_mode_to_google_drive_and_oauth() {
        let tmp = std::env::temp_dir().join(format!("cuprum-drive-adc-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let reg_db = tmp.join("cuprum.sqlite");
        let reg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");

        let mut engine =
            CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default()).unwrap();
        engine
            .drive_store
            .auth_complete_with_identity(
                "prod",
                None,
                "builder@example.com",
                Some("sub-adc-1"),
                true,
                Some("Builder"),
                &["https://www.googleapis.com/auth/drive".to_string()],
                None,
                true,
                "gcloud_adc",
            )
            .unwrap();

        struct RecordingAdcBridge {
            seen: std::sync::Mutex<Vec<(String, String, serde_json::Value)>>,
        }

        impl ExternalAdapterBridge for RecordingAdcBridge {
            fn invoke(
                &self,
                request: &ExternalAdapterRequest,
                _timeout: Duration,
            ) -> Result<ExternalAdapterResponse, ExternalAdapterError> {
                self.seen.lock().unwrap().push((
                    request.service.clone(),
                    request.operation.clone(),
                    request.payload.clone(),
                ));
                Ok(ExternalAdapterResponse {
                    protocol_version: ADAPTER_PROTOCOL_VERSION.to_string(),
                    request_id: request.request_id.clone(),
                    status: "success".to_string(),
                    data: serde_json::json!({
                        "environment": "prod",
                        "account_email": "builder@example.com",
                        "provider_sub": "sub-adc-1",
                        "authenticated": true
                    }),
                    error: None,
                })
            }
        }

        let bridge = RecordingAdcBridge {
            seen: std::sync::Mutex::new(Vec::new()),
        };

        engine
            .invoke_external_service(
                &bridge,
                "google_drive",
                "list_files",
                true,
                serde_json::json!({ "folder_id": "folder_1" }),
                Duration::from_secs(5),
                1,
            )
            .unwrap();
        engine
            .invoke_external_service(
                &bridge,
                "google_oauth",
                "refresh",
                false,
                serde_json::json!({}),
                Duration::from_secs(5),
                1,
            )
            .unwrap();
        engine
            .invoke_external_service(
                &bridge,
                "google_oauth",
                "authenticate",
                false,
                serde_json::json!({ "account_email": "builder@example.com" }),
                Duration::from_secs(5),
                1,
            )
            .unwrap();

        let recorded = bridge.seen.lock().unwrap();
        assert_eq!(recorded[0].2["auth_mode"], "adc");
        assert_eq!(recorded[0].2["account_email"], "builder@example.com");
        assert_eq!(recorded[1].2["auth_mode"], "adc");
        assert!(recorded[2].2.get("auth_mode").is_none());

        // Also verify `ensure_cuprum_folder` persists folder binding & subfolders in SQLite
        struct EnsureFolderBridge;
        impl ExternalAdapterBridge for EnsureFolderBridge {
            fn invoke(
                &self,
                request: &ExternalAdapterRequest,
                _timeout: Duration,
            ) -> Result<ExternalAdapterResponse, ExternalAdapterError> {
                Ok(ExternalAdapterResponse {
                    protocol_version: ADAPTER_PROTOCOL_VERSION.to_string(),
                    request_id: request.request_id.clone(),
                    status: "success".to_string(),
                    data: serde_json::json!({
                        "environment": "prod",
                        "account_email": "builder@example.com",
                        "provider_sub": "sub-adc-1",
                        "folder_id": "fld_cuprum_auto",
                        "folder_name": "CUPRUM",
                        "folder_url": "https://drive.google.com/drive/folders/fld_cuprum_auto",
                        "selection_method": "app_created",
                        "cuprum_root_id": "fld_cuprum_auto",
                        "subfolders": {
                            "projects": "fld_proj",
                            "results": "fld_res"
                        },
                        "can_read": true,
                        "can_create": true,
                        "can_update": true,
                        "can_delete": true,
                        "trashed": false
                    }),
                    error: None,
                })
            }
        }
        engine
            .invoke_external_service(
                &EnsureFolderBridge,
                "google_drive",
                "ensure_cuprum_folder",
                true,
                serde_json::json!({ "folder_name": "CUPRUM" }),
                Duration::from_secs(5),
                1,
            )
            .unwrap();
        let sync_status = engine.drive_store.sync_status("prod").unwrap();
        assert_eq!(sync_status.folder_id.as_deref(), Some("fld_cuprum_auto"));
        assert!(sync_status.folder_validated);
        assert!(sync_status.folder_initialized);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn inspect_repo_schema_status_reports_in_sync_for_repo_pods() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..");
        let status = inspect_repo_schema_status(&repo_root).expect("schema status");
        assert_eq!(status["total_tools"].as_u64(), Some(137));
        assert_eq!(status["schema_matches_manifest"].as_bool(), Some(true));
        assert_eq!(status["in_sync"].as_bool(), Some(true));
        assert_eq!(status["pod_rebuild_required"].as_bool(), Some(false));
    }
}
