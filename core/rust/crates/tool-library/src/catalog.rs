use crate::tool_metadata::{
    CanonicalCatalogFile, CatalogToolRecord, CategoryEntry, CategoryIndexFile,
    RepositoryConfigEntry, RepositoryMapFile, ToolPodManifestsFile,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use thiserror::Error;
use version_discovery_engine::{DiscoveryAdapterKind, ToolSourceSpec};

#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("i/o error reading catalog at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("json parse error in {path}: {source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("unknown tool id `{0}`")]
    ToolNotFound(String),
    #[error("duplicate canonical tool id `{0}` in catalog")]
    DuplicateToolId(String),
}

#[derive(Debug, Clone)]
pub struct ToolCatalog {
    pub catalog_version: String,
    pub tools: Vec<CatalogToolRecord>,
    pub categories: Vec<CategoryEntry>,
    pub repositories: HashMap<String, RepositoryConfigEntry>,
    by_id: HashMap<String, usize>,
}

impl ToolCatalog {
    pub fn load_from_repo_root(repo_root: &Path) -> Result<Self, CatalogError> {
        let catalog_dir = repo_root.join("registry").join("catalog");
        let tools_path = catalog_dir.join("tools.json");
        let cats_path = catalog_dir.join("categories.json");
        let repos_path = catalog_dir.join("repositories.json");

        let tools_raw = std::fs::read_to_string(&tools_path).map_err(|e| CatalogError::Io {
            path: tools_path.display().to_string(),
            source: e,
        })?;
        let tools_file: CanonicalCatalogFile =
            serde_json::from_str(&tools_raw).map_err(|e| CatalogError::Json {
                path: tools_path.display().to_string(),
                source: e,
            })?;

        let cats_raw = std::fs::read_to_string(&cats_path).map_err(|e| CatalogError::Io {
            path: cats_path.display().to_string(),
            source: e,
        })?;
        let cats_file: CategoryIndexFile =
            serde_json::from_str(&cats_raw).map_err(|e| CatalogError::Json {
                path: cats_path.display().to_string(),
                source: e,
            })?;

        let repositories = if repos_path.exists() {
            let repos_raw = std::fs::read_to_string(&repos_path).map_err(|e| CatalogError::Io {
                path: repos_path.display().to_string(),
                source: e,
            })?;
            let parsed: RepositoryMapFile =
                serde_json::from_str(&repos_raw).map_err(|e| CatalogError::Json {
                    path: repos_path.display().to_string(),
                    source: e,
                })?;
            parsed.repositories
        } else {
            HashMap::new()
        };

        Self::from_parts(
            tools_file.catalog_version,
            tools_file.tools,
            cats_file.categories,
            repositories,
        )
    }

    pub fn from_parts(
        catalog_version: String,
        tools: Vec<CatalogToolRecord>,
        categories: Vec<CategoryEntry>,
        repositories: HashMap<String, RepositoryConfigEntry>,
    ) -> Result<Self, CatalogError> {
        let mut by_id = HashMap::with_capacity(tools.len());
        let mut seen = HashSet::with_capacity(tools.len());
        for (idx, tool) in tools.iter().enumerate() {
            let id_low = tool.id.to_ascii_lowercase();
            let name_low = tool.name.to_ascii_lowercase();
            if id_low == "ansys"
                || id_low == "comsol"
                || name_low.contains("ansys")
                || name_low.contains("comsol")
            {
                return Err(CatalogError::DuplicateToolId(format!(
                    "Forbidden externally managed tool `{}`",
                    tool.id
                )));
            }
            if !seen.insert(tool.id.clone()) {
                return Err(CatalogError::DuplicateToolId(tool.id.clone()));
            }
            by_id.insert(tool.id.clone(), idx);
        }
        Ok(Self {
            catalog_version,
            tools,
            categories,
            repositories,
            by_id,
        })
    }

    pub fn get_tool(&self, tool_id: &str) -> Result<&CatalogToolRecord, CatalogError> {
        self.by_id
            .get(tool_id)
            .and_then(|idx| self.tools.get(*idx))
            .ok_or_else(|| CatalogError::ToolNotFound(tool_id.to_string()))
    }

    pub fn list_tools(&self) -> &[CatalogToolRecord] {
        &self.tools
    }

    pub fn list_categories(&self) -> &[CategoryEntry] {
        &self.categories
    }

    pub fn search(&self, query: &str) -> Vec<&CatalogToolRecord> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.tools.iter().collect();
        }
        self.tools
            .iter()
            .filter(|t| {
                t.id.to_ascii_lowercase().contains(&q)
                    || t.name.to_ascii_lowercase().contains(&q)
                    || t.description.to_ascii_lowercase().contains(&q)
                    || t.categories
                        .iter()
                        .any(|c| c.to_ascii_lowercase().contains(&q))
            })
            .collect()
    }

    pub fn tools_in_category(&self, category_id: &str) -> Vec<&CatalogToolRecord> {
        self.tools
            .iter()
            .filter(|t| t.categories.iter().any(|c| c == category_id))
            .collect()
    }

    pub fn source_spec(&self, tool_id: &str) -> Result<ToolSourceSpec, CatalogError> {
        let tool = self.get_tool(tool_id)?;
        let deprecated = tool.verification_status == "deprecated";
        if let Some(repo) = self.repositories.get(tool_id) {
            return Ok(repo.to_source_spec(deprecated));
        }
        let adapter = if tool
            .source
            .repository
            .as_deref()
            .is_some_and(|r| r.contains("github.com"))
        {
            DiscoveryAdapterKind::GithubReleases
        } else if tool
            .source
            .repository
            .as_deref()
            .is_some_and(|r| r.contains("gitlab"))
        {
            DiscoveryAdapterKind::GitlabReleases
        } else if tool
            .source
            .package_source
            .as_deref()
            .is_some_and(|p| p.contains("pypi:") || p.contains("crates:"))
        {
            DiscoveryAdapterKind::PackageMetadata
        } else if tool.source.repository.is_some() {
            DiscoveryAdapterKind::GitTags
        } else {
            DiscoveryAdapterKind::None
        };
        Ok(ToolSourceSpec {
            tool_id: tool.id.clone(),
            adapter,
            repository_url: tool.source.repository.clone(),
            release_url: tool.source.release_url.clone(),
            package_source: tool.source.package_source.clone(),
            official_website: None,
            prerelease_allowed: false,
            deprecated,
        })
    }

    pub fn all_source_specs(&self) -> Vec<ToolSourceSpec> {
        self.tools
            .iter()
            .filter_map(|t| self.source_spec(&t.id).ok())
            .collect()
    }

    pub fn load_pod_manifests(repo_root: &Path) -> Result<ToolPodManifestsFile, CatalogError> {
        let path = repo_root
            .join("registry")
            .join("catalog")
            .join("pod-manifests.json");
        let raw = std::fs::read_to_string(&path).map_err(|e| CatalogError::Io {
            path: path.display().to_string(),
            source: e,
        })?;
        serde_json::from_str(&raw).map_err(|e| CatalogError::Json {
            path: path.display().to_string(),
            source: e,
        })
    }

    pub fn read_pod_schema_sha256(repo_root: &Path) -> Option<String> {
        Self::load_pod_manifests(repo_root)
            .ok()
            .map(|m| m.schema_sha256)
            .filter(|s| !s.is_empty())
    }
}
