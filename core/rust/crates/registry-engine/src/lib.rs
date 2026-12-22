//! Registry loading, structural validation, SQLite persistence, and querying.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RegistryError {
    #[error("I/O error reading registry: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("duplicate tool_id `{0}` in registry")]
    DuplicateToolId(String),
    #[error("forbidden externally managed tool `{0}` found in registry")]
    ForbiddenExternalTool(String),
    #[error("tool `{0}` not found in registry")]
    ToolNotFound(String),
    #[error("category `{0}` not found in registry")]
    CategoryNotFound(String),
    #[error("SQLite registry integrity check failed: {0}")]
    DatabaseCorrupt(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolRegistry {
    #[serde(rename = "$schema")]
    pub schema: String,
    pub registry_name: String,
    pub registry_version: String,
    pub last_updated: String,
    #[serde(default)]
    pub excluded_externally_managed: Vec<String>,
    pub categories: Vec<CategoryRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryRecord {
    pub category_id: String,
    pub category_name: String,
    pub description: String,
    pub tools: Vec<ToolRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolRecord {
    pub tool_id: String,
    pub name: String,
    pub subcategory: String,
    pub purpose: String,
    pub sources: ToolSources,
    pub version: VersionInfo,
    pub size: SizeInfo,
    pub dependencies: Vec<String>,
    pub system_libraries: Vec<String>,
    pub container: ContainerSpec,
    pub hardware_requirements: HardwareRequirements,
    pub execution: ExecutionSpec,
    pub license: Option<String>,
    pub proprietary_restrictions: ProprietaryRestrictions,
    pub installation: InstallationSpec,
    pub verification: VerificationInfo,
    #[serde(default)]
    pub editions: Vec<ToolEditionOption>,
    #[serde(default)]
    pub platform_requirements: Option<PlatformRequirementsSpec>,
    #[serde(default)]
    pub runtime_requirements: Vec<RuntimeRequirementSpec>,
    #[serde(default)]
    pub installation_conditions: Option<InstallationConditionsSpec>,
    #[serde(default)]
    pub pod_spec: Option<ToolPodSpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlatformRequirementsSpec {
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
pub struct ToolSources {
    pub official_website: Option<String>,
    pub repository: Option<String>,
    pub documentation: Option<String>,
    pub package_source: Option<String>,
    pub is_official_upstream: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionInfo {
    pub latest_stable: Option<String>,
    pub pinned_version: Option<String>,
    pub verification_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SizeInfo {
    pub download_mb: Option<f64>,
    pub installed_mb: Option<f64>,
    pub container_image_mb: Option<f64>,
    pub dependency_overhead_mb: Option<f64>,
    pub estimate_confidence: String,
    #[serde(default)]
    pub measurement_source: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeRequirementSpec {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub version_constraint: Option<String>,
    #[serde(default)]
    pub resolved_version: Option<String>,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationConditionsSpec {
    #[serde(default)]
    pub method: Option<String>,
    pub isolation_strategy: String,
    #[serde(default)]
    pub preconditions: Vec<String>,
    #[serde(default)]
    pub requires_confirmation: bool,
    #[serde(default)]
    pub blocked_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagePinSpec {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VenvPodSpec {
    pub venv_name: String,
    pub venv_path: String,
    #[serde(default)]
    pub packages: Vec<PackagePinSpec>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodSecurityProfileSpec {
    #[serde(default)]
    pub rootless: bool,
    #[serde(default)]
    pub cap_drop_all: bool,
    #[serde(default)]
    pub no_new_privileges: bool,
    #[serde(default)]
    pub network_mode: String,
    #[serde(default)]
    pub privileged: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPodSpec {
    #[serde(default)]
    pub pod_buildable: bool,
    #[serde(default)]
    pub image_ref: Option<String>,
    #[serde(default)]
    pub containerfile_path: Option<String>,
    #[serde(default)]
    pub base_image: Option<String>,
    #[serde(default)]
    pub apt_packages: Vec<PackagePinSpec>,
    #[serde(default)]
    pub venv_spec: Option<VenvPodSpec>,
    #[serde(default)]
    pub conda_packages: Vec<PackagePinSpec>,
    #[serde(default)]
    pub security_profile: PodSecurityProfileSpec,
    #[serde(default)]
    pub pod_spec_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContainerSpec {
    pub category_image: String,
    pub base_image: Option<String>,
    pub installation_method: Option<String>,
    pub run_command: Option<String>,
    pub volumes: Vec<String>,
    pub environment_variables: Vec<String>,
    pub privileged: bool,
    pub gui_required: bool,
    pub hardware_access: Vec<String>,
    #[serde(default)]
    pub network_requested: bool,
    #[serde(default)]
    pub network_destinations: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArchitectureArtifactSpec {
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
pub struct HardwareRequirements {
    pub minimum_cpu_cores: Option<u32>,
    pub recommended_ram_mb: Option<u64>,
    pub gpu_required: bool,
    pub gpu_backend: Option<String>,
    pub cuda_version: Option<String>,
    pub required_os: Vec<String>,
    pub architecture: Vec<String>,
    #[serde(default)]
    pub architecture_artifacts: HashMap<String, ArchitectureArtifactSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionSpec {
    pub supported_modes: Vec<String>,
    pub colab_compatibility: String,
    pub entrypoint: Option<String>,
    pub verification_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProprietaryRestrictions {
    pub is_proprietary: bool,
    pub redistribution_allowed: bool,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallationSpec {
    pub install_command: Option<String>,
    pub update_command: Option<String>,
    pub uninstall_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationInfo {
    pub status: String,
    pub last_checked: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingMetadataReport {
    pub tool_id: String,
    pub missing_fields: Vec<String>,
    pub verification_status: String,
}

pub struct RegistryStore {
    registry: ToolRegistry,
    conn: Connection,
}

impl RegistryStore {
    pub fn from_json_file(
        manifest_path: &Path,
        db_path: Option<&Path>,
    ) -> Result<Self, RegistryError> {
        let raw = std::fs::read_to_string(manifest_path)?;
        let registry: ToolRegistry = serde_json::from_str(&raw)?;
        Self::from_registry(registry, db_path)
    }

    pub fn from_registry(
        registry: ToolRegistry,
        db_path: Option<&Path>,
    ) -> Result<Self, RegistryError> {
        validate_invariants(&registry)?;
        let conn = match db_path {
            Some(path) => {
                let had_data = path.metadata().map(|m| m.len() > 0).unwrap_or(false);
                let c = Connection::open(path)?;
                if had_data {
                    let status: String = c.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
                    if !status.eq_ignore_ascii_case("ok") {
                        return Err(RegistryError::DatabaseCorrupt(status));
                    }
                }
                c
            }
            None => Connection::open_in_memory()?,
        };
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;",
        )?;
        let store = Self { registry, conn };
        store.init_schema()?;
        store.sync_to_sqlite()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), RegistryError> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS categories (
                category_id TEXT PRIMARY KEY,
                category_name TEXT NOT NULL,
                description TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS tools (
                tool_id TEXT PRIMARY KEY,
                category_id TEXT NOT NULL,
                name TEXT NOT NULL,
                subcategory TEXT NOT NULL,
                purpose TEXT NOT NULL,
                license TEXT,
                category_image TEXT NOT NULL,
                colab_compatibility TEXT NOT NULL,
                verification_status TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                FOREIGN KEY (category_id) REFERENCES categories(category_id)
            );
            CREATE TABLE IF NOT EXISTS installed_tools (
                tool_id TEXT PRIMARY KEY,
                installed_version TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    pub fn sync_to_sqlite(&self) -> Result<(), RegistryError> {
        let tx = self.conn.unchecked_transaction()?;
        for cat in &self.registry.categories {
            tx.execute(
                "INSERT INTO categories (category_id, category_name, description) VALUES (?1, ?2, ?3)
                 ON CONFLICT(category_id) DO UPDATE SET
                   category_name = excluded.category_name,
                   description = excluded.description",
                params![cat.category_id, cat.category_name, cat.description],
            )?;
            for tool in &cat.tools {
                let payload = serde_json::to_string(tool)?;
                tx.execute(
                    "INSERT INTO tools (
                        tool_id, category_id, name, subcategory, purpose, license,
                        category_image, colab_compatibility, verification_status, payload_json
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                    ON CONFLICT(tool_id) DO UPDATE SET
                      category_id = excluded.category_id,
                      name = excluded.name,
                      subcategory = excluded.subcategory,
                      purpose = excluded.purpose,
                      license = excluded.license,
                      category_image = excluded.category_image,
                      colab_compatibility = excluded.colab_compatibility,
                      verification_status = excluded.verification_status,
                      payload_json = excluded.payload_json",
                    params![
                        tool.tool_id,
                        cat.category_id,
                        tool.name,
                        tool.subcategory,
                        tool.purpose,
                        tool.license,
                        tool.container.category_image,
                        tool.execution.colab_compatibility,
                        tool.verification.status,
                        payload
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    pub fn get_category(&self, category_id: &str) -> Result<&CategoryRecord, RegistryError> {
        self.registry
            .categories
            .iter()
            .find(|c| c.category_id == category_id)
            .ok_or_else(|| RegistryError::CategoryNotFound(category_id.to_string()))
    }

    pub fn get_tool(&self, tool_id: &str) -> Result<&ToolRecord, RegistryError> {
        self.registry
            .categories
            .iter()
            .flat_map(|c| c.tools.iter())
            .find(|t| t.tool_id == tool_id)
            .ok_or_else(|| RegistryError::ToolNotFound(tool_id.to_string()))
    }

    pub fn tool_map(&self) -> HashMap<&str, &ToolRecord> {
        self.registry
            .categories
            .iter()
            .flat_map(|c| c.tools.iter())
            .map(|t| (t.tool_id.as_str(), t))
            .collect()
    }

    pub fn set_installed_version(&self, tool_id: &str, version: &str) -> Result<(), RegistryError> {
        let _ = self.get_tool(tool_id)?;
        let now = jiff::Timestamp::now().to_string();
        self.conn.execute(
            "INSERT OR REPLACE INTO installed_tools (tool_id, installed_version, updated_at) VALUES (?1, ?2, ?3)",
            params![tool_id, version, now],
        )?;
        Ok(())
    }

    pub fn get_installed_version(&self, tool_id: &str) -> Result<Option<String>, RegistryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT installed_version FROM installed_tools WHERE tool_id = ?1")?;
        let mut rows = stmt.query(params![tool_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row.get(0)?))
        } else {
            Ok(None)
        }
    }

    pub fn detect_incomplete_records(&self) -> Vec<MissingMetadataReport> {
        let mut reports = Vec::new();
        for cat in &self.registry.categories {
            for tool in &cat.tools {
                let mut missing = Vec::new();
                if tool.version.latest_stable.is_none() {
                    missing.push("version.latest_stable".to_string());
                }
                if tool.size.installed_mb.is_none() {
                    missing.push("size.installed_mb".to_string());
                }
                if tool.sources.repository.is_none()
                    && !tool.proprietary_restrictions.is_proprietary
                {
                    missing.push("sources.repository".to_string());
                }
                if !missing.is_empty() || tool.verification.status != "verified" {
                    reports.push(MissingMetadataReport {
                        tool_id: tool.tool_id.clone(),
                        missing_fields: missing,
                        verification_status: tool.verification.status.clone(),
                    });
                }
            }
        }
        reports
    }

    pub fn sqlite_tool_count(&self) -> Result<usize, RegistryError> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM tools", [], |r| r.get(0))?;
        Ok(count as usize)
    }

    pub fn list_legacy_installed_tools(
        &self,
    ) -> Result<Vec<(String, String, String)>, RegistryError> {
        let table_exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='installed_tools'",
            [],
            |r| r.get(0),
        )?;
        if table_exists == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT tool_id, installed_version, updated_at FROM installed_tools")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

fn validate_invariants(registry: &ToolRegistry) -> Result<(), RegistryError> {
    let mut seen = HashSet::new();
    for cat in &registry.categories {
        for tool in &cat.tools {
            let id_lower = tool.tool_id.to_ascii_lowercase();
            let name_lower = tool.name.to_ascii_lowercase();
            if id_lower == "ansys"
                || id_lower == "comsol"
                || name_lower.contains("ansys")
                || name_lower.contains("comsol")
            {
                return Err(RegistryError::ForbiddenExternalTool(tool.tool_id.clone()));
            }
            if !seen.insert(tool.tool_id.clone()) {
                return Err(RegistryError::DuplicateToolId(tool.tool_id.clone()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn loads_full_registry_into_sqlite() {
        let store = RegistryStore::from_json_file(&manifest_path(), None)
            .expect("electronics-tools.json must load cleanly");
        assert_eq!(store.registry().categories.len(), 11);
        assert_eq!(store.sqlite_tool_count().expect("sqlite count"), 137);
        let tcad = store
            .get_category("semiconductor_tcad")
            .expect("tcad category");
        assert_eq!(tcad.tools.len(), 17);
        store
            .set_installed_version("devsim", "2.8.0")
            .expect("record installed version");
        assert_eq!(
            store
                .get_installed_version("devsim")
                .expect("query installed"),
            Some("2.8.0".to_string())
        );
    }

    #[test]
    fn enforces_wal_foreign_keys_and_rejects_corrupted_sqlite_file() {
        let tmp = std::env::temp_dir().join(format!(
            "cuprum-reg-qual-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("cuprum.sqlite");

        {
            let store = RegistryStore::from_json_file(&manifest_path(), Some(&db_path)).unwrap();
            let fk: i64 = store
                .conn
                .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
                .unwrap();
            let jm: String = store
                .conn
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert_eq!(fk, 1);
            assert_eq!(jm.to_ascii_lowercase(), "wal");
            // Verify repeated sync preserves FK integrity
            store.sync_to_sqlite().unwrap();
        }

        let junk = b"CORRUPTED_REGISTRY_SQLITE_BYTES";
        std::fs::write(&db_path, junk).unwrap();
        let err = match RegistryStore::from_json_file(&manifest_path(), Some(&db_path)) {
            Ok(_) => panic!("corrupted registry DB must fail cleanly"),
            Err(e) => e,
        };
        assert!(matches!(
            err,
            RegistryError::Sqlite(_) | RegistryError::DatabaseCorrupt(_)
        ));
        assert_eq!(std::fs::read(&db_path).unwrap(), junk);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
