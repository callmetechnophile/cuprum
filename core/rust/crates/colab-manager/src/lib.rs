//! Google Colab capability and session state management (isolated from Python Colab CLI).

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ColabError {
    #[error("Colab runtime is not authenticated")]
    NotAuthenticated,
    #[error("nested Podman containers are unsupported in standard Google Colab runtimes")]
    NestedPodmanUnsupported,
    #[error("Colab runtime `{0}` unavailable: {1}")]
    RuntimeUnavailable(String, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColabAccelerator {
    Cpu,
    Gpu,
    Tpu,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColabCapabilities {
    pub authenticated: bool,
    pub session_active: bool,
    pub cpu_available: bool,
    pub gpu_available: bool,
    pub gpu_model: Option<String>,
    pub gpu_vram_mb: Option<u64>,
    pub tpu_available: bool,
    pub system_ram_mb: Option<u64>,
    pub disk_available_mb: Option<u64>,
    pub quota_note: Option<String>,
}

impl Default for ColabCapabilities {
    /// Conservative default: never assume GPU/TPU/session availability simply from installation.
    fn default() -> Self {
        Self {
            authenticated: false,
            session_active: false,
            cpu_available: false,
            gpu_available: false,
            gpu_model: None,
            gpu_vram_mb: None,
            tpu_available: false,
            system_ram_mb: None,
            disk_available_mb: None,
            quota_note: Some("Colab capability requires live authenticated discovery.".to_string()),
        }
    }
}

pub fn validate_colab_bootstrap(
    caps: &ColabCapabilities,
    accelerator: ColabAccelerator,
    requires_podman: bool,
) -> Result<(), ColabError> {
    if !caps.authenticated {
        return Err(ColabError::NotAuthenticated);
    }
    if requires_podman {
        return Err(ColabError::NestedPodmanUnsupported);
    }
    match accelerator {
        ColabAccelerator::Cpu if !caps.cpu_available => Err(ColabError::RuntimeUnavailable(
            "colab_cpu".to_string(),
            "CPU runtime not reported as available".to_string(),
        )),
        ColabAccelerator::Gpu if !caps.gpu_available => Err(ColabError::RuntimeUnavailable(
            "colab_gpu".to_string(),
            "GPU runtime not reported as available".to_string(),
        )),
        ColabAccelerator::Tpu if !caps.tpu_available => Err(ColabError::RuntimeUnavailable(
            "colab_tpu".to_string(),
            "TPU runtime not reported as available".to_string(),
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_does_not_assume_gpu_and_blocks_nested_podman() {
        let caps = ColabCapabilities::default();
        assert!(!caps.authenticated);
        assert!(!caps.gpu_available);

        let authed_gpu = ColabCapabilities {
            authenticated: true,
            cpu_available: true,
            gpu_available: true,
            ..Default::default()
        };
        assert!(validate_colab_bootstrap(&authed_gpu, ColabAccelerator::Gpu, true).is_err());
        assert!(validate_colab_bootstrap(&authed_gpu, ColabAccelerator::Gpu, false).is_ok());
    }
}
