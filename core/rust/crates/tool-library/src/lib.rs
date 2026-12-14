pub mod catalog;
pub mod compatibility;
pub mod dependency_resolver;
pub mod installation_resolver;
pub mod notifications;
pub mod registry;
pub mod tool_metadata;
pub mod update_discovery;

pub use catalog::{CatalogError, ToolCatalog};
pub use compatibility::{assess_tool_compatibility, CompatibilityAssessment, HostTargetSpec};
pub use dependency_resolver::{resolve_tool_dependencies, DependencyError};
pub use installation_resolver::{
    inspect_tool_status, install_tool_on_demand, install_tool_with_options, InstallAction,
    InstallationError, LiveContainerProvisioner, ProvisionResult, ToolProvisioner,
    ToolStatusSummary,
};
pub use notifications::{build_startup_update_report, StartupUpdateItem, StartupUpdateReport};
pub use registry::{
    ensure_library_schema, get_installed_tool, list_installed_tools, list_update_history,
    record_update_history, upsert_installed_tool, InstalledToolRow, LibraryRegistryError,
    ToolUpdateHistoryRow,
};
pub use tool_metadata::{
    CanonicalCatalogFile, CatalogCompatibility, CatalogInstallation, CatalogSource,
    CatalogToolRecord, CatalogVersion, CategoryEntry, CategoryIndexFile, RepositoryConfigEntry,
    RepositoryMapFile, ToolEditionOption, ToolInspection,
};
pub use update_discovery::{
    defer_tool_update, execute_tool_update, execute_update_all, ignore_tool_version,
    inspect_single_tool_update, list_available_updates, ToolUpdateOutcome, UpdateCandidate,
    UpdateError, UpdateExecutionReport, UpdatePlan,
};
