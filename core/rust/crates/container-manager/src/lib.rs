//! Podman and Buildah container orchestration abstractions.

use registry_engine::ToolRecord;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::process::Command;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ContainerError {
    #[error("refused to launch unrelated container `{requested}` when active category image is `{expected}`")]
    UnrelatedContainerRejected { requested: String, expected: String },
    #[error("proprietary tool `{0}` cannot be bundled into automated container builds")]
    ProprietaryRedistributionBlocked(String),
    #[error("command `{0}` failed: {1}")]
    RuntimeFailure(String, String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceLimits {
    pub memory_mb: u64,
    pub cpu_cores: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContainerInvocationPlan {
    pub binary: String,
    pub args: Vec<String>,
    pub category_image: String,
    pub isolated_volumes: Vec<String>,
}

#[derive(Debug, Default)]
pub struct ContainerManager {
    active_category_images: HashSet<String>,
    installed_tools_by_image: std::collections::HashMap<String, HashSet<String>>,
}

impl ContainerManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Plans a Podman run invocation scoped strictly to the tool's category image.
    pub fn plan_podman_run(
        &self,
        tool: &ToolRecord,
        project_host_dir: &str,
        limits: &ResourceLimits,
        command: &[String],
    ) -> Result<ContainerInvocationPlan, ContainerError> {
        let image = &tool.container.category_image;
        let mut args = vec![
            "run".to_string(),
            "--rm".to_string(),
            format!("--memory={}m", limits.memory_mb),
            format!("--cpus={:.2}", limits.cpu_cores),
            "-v".to_string(),
            format!("{}:/workspace:Z", project_host_dir),
            "-w".to_string(),
            "/workspace".to_string(),
        ];

        for env_var in &tool.container.environment_variables {
            args.push("-e".to_string());
            args.push(env_var.clone());
        }

        if tool.container.gui_required {
            args.push("-e".to_string());
            args.push("DISPLAY".to_string());
        }

        args.push(image.clone());
        args.extend(command.iter().cloned());

        Ok(ContainerInvocationPlan {
            binary: "podman".to_string(),
            args,
            category_image: image.clone(),
            isolated_volumes: vec![format!("{}:/workspace:Z", project_host_dir)],
        })
    }

    /// Plans a Buildah build command for a modular category Containerfile.
    pub fn plan_buildah_build(
        &self,
        tool: &ToolRecord,
        containerfile_path: &str,
        context_dir: &str,
    ) -> Result<ContainerInvocationPlan, ContainerError> {
        if tool.proprietary_restrictions.is_proprietary
            && !tool.proprietary_restrictions.redistribution_allowed
        {
            return Err(ContainerError::ProprietaryRedistributionBlocked(
                tool.tool_id.clone(),
            ));
        }

        let image = &tool.container.category_image;
        let args = vec![
            "bud".to_string(),
            "-f".to_string(),
            containerfile_path.to_string(),
            "-t".to_string(),
            format!("localhost/{image}:latest"),
            context_dir.to_string(),
        ];

        Ok(ContainerInvocationPlan {
            binary: "buildah".to_string(),
            args,
            category_image: image.clone(),
            isolated_volumes: Vec::new(),
        })
    }

    pub fn track_installed_tool(&mut self, category_image: &str, tool_id: &str) {
        self.active_category_images
            .insert(category_image.to_string());
        self.installed_tools_by_image
            .entry(category_image.to_string())
            .or_default()
            .insert(tool_id.to_string());
    }

    pub fn installed_tools_for(&self, category_image: &str) -> Vec<String> {
        let mut items: Vec<String> = self
            .installed_tools_by_image
            .get(category_image)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        items.sort();
        items
    }

    /// Probes whether Podman is reachable in the current runtime.
    pub fn is_podman_available() -> bool {
        Command::new("podman")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use registry_engine::RegistryStore;
    use std::path::PathBuf;

    fn load_store() -> RegistryStore {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        RegistryStore::from_json_file(&p, None).expect("load store")
    }

    #[test]
    fn plans_scoped_podman_run_and_blocks_proprietary_buildah() {
        let store = load_store();
        let mgr = ContainerManager::new();
        let devsim = store.get_tool("devsim").unwrap();
        let plan = mgr
            .plan_podman_run(
                devsim,
                "/mnt/d/Electronics/projects/mosfet",
                &ResourceLimits {
                    memory_mb: 4096,
                    cpu_cores: 4.0,
                },
                &["python3".to_string(), "sim.py".to_string()],
            )
            .expect("plan devsim run");
        assert_eq!(plan.category_image, "cuprum-tcad");
        assert!(plan.args.contains(&"--memory=4096m".to_string()));

        let saleae = store.get_tool("saleae_logic").unwrap();
        assert!(mgr
            .plan_buildah_build(saleae, "Containerfile", ".")
            .is_err());
    }
}
