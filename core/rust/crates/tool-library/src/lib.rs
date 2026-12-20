pub mod catalog;
pub mod compatibility;
pub mod dependency_resolver;
pub mod installation_resolver;
pub mod notifications;
pub mod registry;
pub mod tool_metadata;
pub mod update_discovery;

pub use catalog::{CatalogError, ToolCatalog};
pub use compatibility::{
    assess_host_binary_libc_compatibility, assess_tool_compatibility,
    select_release_asset_for_arch, CompatibilityAssessment, HostTargetSpec, ReleaseAssetMetadata,
};
pub use dependency_resolver::{
    resolve_tool_dependencies, resolve_tool_dependencies_for_arch, DependencyError,
};
pub use installation_resolver::{
    acquire_image_op_lock, evaluate_probe_version_outcome, extract_version_from_probe_output,
    extract_version_from_tool_probe, find_active_jobs_for_tool, find_installed_reverse_dependents,
    inspect_tool_status, install_tool_on_demand, install_tool_with_options, rollback_tool,
    uninstall_tool, ImageOpLockGuard, InstallAction, InstallationError, LiveContainerProvisioner,
    MeasuredVersionEvaluation, ProvisionResult, ToolLifecycleState, ToolProvisioner,
    ToolRollbackOutcome, ToolStatusSummary, ToolUninstallOutcome, VerificationAxes,
    VerificationLevel,
};
pub use notifications::{build_startup_update_report, StartupUpdateItem, StartupUpdateReport};
pub use registry::{
    delete_installed_tool, ensure_library_schema, get_installed_tool, latest_rollback_candidate,
    list_all_installed_tool_records, list_installed_tools, list_update_history,
    record_update_history, upsert_installed_tool, InstalledToolRow, LibraryRegistryError,
    ToolUpdateHistoryRow,
};
pub use tool_metadata::{
    CanonicalCatalogFile, CatalogCompatibility, CatalogInstallation, CatalogPlatformRequirements,
    CatalogSource, CatalogToolRecord, CatalogVersion, CategoryEntry, CategoryIndexFile,
    RepositoryConfigEntry, RepositoryMapFile, ToolEditionOption, ToolInspection,
};
pub use update_discovery::{
    defer_tool_update, execute_tool_update, execute_update_all, ignore_tool_version,
    inspect_single_tool_update, list_available_updates, ToolUpdateOutcome, UpdateCandidate,
    UpdateError, UpdateExecutionReport, UpdatePlan,
};
