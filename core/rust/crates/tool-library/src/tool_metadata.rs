use registry_engine::{InstallationConditionsSpec, RuntimeRequirementSpec, SizeInfo, ToolPodSpec};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use version_discovery_engine::{DiscoveryAdapterKind, ToolSourceSpec};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalCatalogFile {
    pub catalog_version: String,
    pub generated_at: String,
    pub excluded_externally_managed: Vec<String>,
    pub total_tools: usize,
    pub tools: Vec<CatalogToolRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogProprietary {
    #[serde(default)]
    pub is_proprietary: bool,
    #[serde(default = "default_true")]
    pub redistribution_allowed: bool,
}

fn default_true() -> bool {
    true
}

impl Default for CatalogProprietary {
    fn default() -> Self {
        Self {
            is_proprietary: false,
            redistribution_allowed: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolEditionOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub is_default: bool,
    pub requires_license: bool,
    pub license: String,
    pub redistribution_allowed: bool,
    #[serde(default)]
    pub package_name: Option<String>,
    pub install_command: String,
    #[serde(default)]
    pub update_command: Option<String>,
    #[serde(default)]
    pub uninstall_command: Option<String>,
    #[serde(default)]
    pub verification_command: Option<String>,
    #[serde(default)]
    pub license_prompt: Option<String>,
    #[serde(default)]
    pub denied_message: Option<String>,
    #[serde(default)]
    pub sales_url: Option<String>,
    #[serde(default)]
    pub faq_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogToolRecord {
    pub id: String,
    pub name: String,
    pub categories: Vec<String>,
    pub description: String,
    pub source: CatalogSource,
    pub version: CatalogVersion,
    pub installation: CatalogInstallation,
    pub compatibility: CatalogCompatibility,
    pub license: Option<String>,
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub system_libraries: Vec<String>,
    pub verification_status: String,
    #[serde(default)]
    pub official_website: Option<String>,
    #[serde(default)]
    pub documentation: Option<String>,
    #[serde(default)]
    pub proprietary_restrictions: Option<CatalogProprietary>,
    #[serde(default)]
    pub verification_command: Option<String>,
    #[serde(default)]
    pub editions: Vec<ToolEditionOption>,
    #[serde(default)]
    pub architecture_artifacts: HashMap<String, ArchitectureArtifactEntry>,
    #[serde(default)]
    pub platform_requirements: Option<CatalogPlatformRequirements>,
    #[serde(default)]
    pub size: Option<SizeInfo>,
    #[serde(default)]
    pub runtime_requirements: Vec<RuntimeRequirementSpec>,
    #[serde(default)]
    pub installation_conditions: Option<InstallationConditionsSpec>,
    #[serde(default)]
    pub pod_spec: Option<ToolPodSpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolPodManifestEntry {
    #[serde(default)]
    pub pod_buildable: bool,
    #[serde(default)]
    pub image_ref: Option<String>,
    #[serde(default)]
    pub containerfile_path: Option<String>,
    #[serde(default)]
    pub isolation_strategy: String,
    #[serde(default)]
    pub pod_spec_sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolPodManifestsFile {
    #[serde(default)]
    pub schema_path: String,
    #[serde(default)]
    pub schema_sha256: String,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub total_tools: usize,
    #[serde(default)]
    pub pods: HashMap<String, ToolPodManifestEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogPlatformRequirements {
    #[serde(default)]
    pub container_base_distro: Option<String>,
    #[serde(default)]
    pub container_base_image: Option<String>,
    #[serde(default)]
    pub required_libc: Option<String>,
    #[serde(default)]
    pub supported_host_distros: Vec<String>,
    #[serde(default)]
    pub required_kernel_capabilities: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureArtifactEntry {
    #[serde(default)]
    pub package_name: Option<String>,
    #[serde(default)]
    pub artifact_url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub asset_architecture: Option<String>,
    #[serde(default)]
    pub oci_platforms: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub install_command: Option<String>,
    #[serde(default)]
    pub update_command: Option<String>,
    #[serde(default)]
    pub verification_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogSource {
    #[serde(rename = "type")]
    pub source_type: String,
    pub repository: Option<String>,
    pub release_url: Option<String>,
    pub official_source_verified: bool,
    pub verification_status: String,
    #[serde(default)]
    pub package_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogVersion {
    pub installed_version: Option<String>,
    pub latest_available_version: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_successful_check_at: Option<String>,
    pub update_available: bool,
    #[serde(default)]
    pub version_extraction_rule: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogInstallation {
    pub method: Option<String>,
    pub package_name: Option<String>,
    pub container_image: Option<String>,
    pub container_tag: Option<String>,
    pub container_digest: Option<String>,
    #[serde(default)]
    pub install_command: Option<String>,
    #[serde(default)]
    pub update_command: Option<String>,
    #[serde(default)]
    pub uninstall_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogCompatibility {
    pub debian_versions: Vec<String>,
    pub architectures: Vec<String>,
    pub gui_required: bool,
    pub gpu_required: bool,
    pub hardware_access_required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryIndexFile {
    pub registry_version: String,
    pub categories: Vec<CategoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryEntry {
    pub category_id: String,
    pub category_name: String,
    pub description: String,
    pub container_image: String,
    pub tool_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepositoryMapFile {
    pub generated_at: String,
    pub repositories: std::collections::HashMap<String, RepositoryConfigEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepositoryConfigEntry {
    pub id: String,
    pub discovery_adapter: String,
    pub repository: Option<String>,
    pub release_url: Option<String>,
    pub package_source: Option<String>,
    pub official_website: Option<String>,
    #[serde(default)]
    pub prerelease_allowed: bool,
}

impl RepositoryConfigEntry {
    pub fn to_source_spec(&self, deprecated: bool) -> ToolSourceSpec {
        let adapter = match self.discovery_adapter.as_str() {
            "github_releases" => DiscoveryAdapterKind::GithubReleases,
            "gitlab_releases" => DiscoveryAdapterKind::GitlabReleases,
            "package_metadata" | "pypi" | "debian_apt" => DiscoveryAdapterKind::PackageMetadata,
            "vendor_metadata" => DiscoveryAdapterKind::VendorMetadata,
            "git_tags" => DiscoveryAdapterKind::GitTags,
            _ => DiscoveryAdapterKind::None,
        };
        ToolSourceSpec {
            tool_id: self.id.clone(),
            adapter,
            repository_url: self.repository.clone(),
            release_url: self.release_url.clone(),
            package_source: self.package_source.clone(),
            official_website: self.official_website.clone(),
            prerelease_allowed: self.prerelease_allowed,
            deprecated,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolInspection {
    pub tool: CatalogToolRecord,
    pub installed_version: Option<String>,
    pub install_state: String,
    pub container_digest: Option<String>,
    pub latest_available_version: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_successful_check_at: Option<String>,
    pub update_available: bool,
    pub check_status: String,
    pub release_url: Option<String>,
    pub compatibility_ok: bool,
    pub compatibility_reasons: Vec<String>,
    pub resolved_dependencies: Vec<String>,
}
