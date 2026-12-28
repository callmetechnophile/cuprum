//! Logical 50 GB 8-bucket cache/staging budget enforcement and WSL VHDX tracking.
//!
//! Budget breakdown (50 GB total):
//! - Podman cache: 15 GB
//! - APT cache: 3 GB
//! - Git/build cache: 7 GB
//! - Language package caches: 8 GB
//! - Colab staging: 5 GB
//! - Simulation temporary data: 7 GB
//! - Installer staging: 3 GB
//! - Headroom: 2 GB
//!
//! Thresholds: Warn at 40 GB, Critical at 45 GB, Stop new staging at 50 GB.
//! Never automatically deletes user projects or simulation results.

pub mod cache;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const GIB: u64 = 1024 * 1024 * 1024;
pub const BUDGET_BYTES: u64 = 50 * GIB;
pub const WARN_THRESHOLD_BYTES: u64 = 40 * GIB;
pub const CRITICAL_THRESHOLD_BYTES: u64 = 45 * GIB;

pub const CAP_PODMAN_CACHE_BYTES: u64 = 15 * GIB;
pub const CAP_APT_CACHE_BYTES: u64 = 3 * GIB;
pub const CAP_GIT_BUILD_CACHE_BYTES: u64 = 7 * GIB;
pub const CAP_LANG_PKG_CACHE_BYTES: u64 = 8 * GIB;
pub const CAP_COLAB_STAGING_BYTES: u64 = 5 * GIB;
pub const CAP_SIM_TEMP_BYTES: u64 = 7 * GIB;
pub const CAP_INSTALLER_STAGING_BYTES: u64 = 3 * GIB;
pub const CAP_HEADROOM_BYTES: u64 = 2 * GIB;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("staging blocked: requested {requested_bytes} bytes exceeds 50 GB logical budget (used: {used_bytes} bytes, limit: {limit_bytes} bytes)")]
    BudgetExceeded {
        used_bytes: u64,
        requested_bytes: u64,
        limit_bytes: u64,
    },
    #[error("refused automatic deletion of protected path category `{0}`")]
    ProtectedDataDeletionRefused(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetSeverity {
    Normal,
    Warning,
    Critical,
    Blocked,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StorageUsage {
    pub podman_cache_bytes: u64,
    #[serde(default)]
    pub apt_cache_bytes: u64,
    #[serde(default)]
    pub git_build_cache_bytes: u64,
    #[serde(default)]
    pub package_cache_bytes: u64,
    #[serde(default)]
    pub colab_staging_bytes: u64,
    #[serde(default)]
    pub staging_bytes: u64,
    #[serde(default)]
    pub installer_staging_bytes: u64,
    #[serde(default)]
    pub wsl_vhdx_bytes: u64,
    #[serde(default)]
    pub user_projects_bytes: u64,
    #[serde(default)]
    pub simulation_results_bytes: u64,
}

impl StorageUsage {
    pub fn logical_cache_bytes(&self) -> u64 {
        self.podman_cache_bytes
            .saturating_add(self.apt_cache_bytes)
            .saturating_add(self.git_build_cache_bytes)
            .saturating_add(self.package_cache_bytes)
            .saturating_add(self.colab_staging_bytes)
            .saturating_add(self.staging_bytes)
            .saturating_add(self.installer_staging_bytes)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BucketStatus {
    pub name: String,
    pub used_bytes: u64,
    pub allocated_cap_bytes: u64,
    pub over_allocation: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageBudgetReport {
    pub used_cache_bytes: u64,
    pub budget_bytes: u64,
    pub remaining_bytes: u64,
    pub headroom_bytes: u64,
    pub severity: BudgetSeverity,
    pub staging_allowed: bool,
    pub message: String,
    pub buckets: Vec<BucketStatus>,
    pub wsl_vhdx_bytes: u64,
    pub protected_user_data_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct StorageManager {
    usage: StorageUsage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupBucketPlan {
    pub bucket: String,
    pub reclaimable_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupPreview {
    pub buckets: Vec<CleanupBucketPlan>,
    pub total_reclaimable_bytes: u64,
    pub confirmation_required: bool,
    pub protected_paths_untouched: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupOutcome {
    pub cleaned_buckets: Vec<String>,
    pub reclaimed_bytes: u64,
    pub report_after: StorageBudgetReport,
}

impl StorageManager {
    pub fn new(usage: StorageUsage) -> Self {
        Self { usage }
    }

    pub fn usage(&self) -> &StorageUsage {
        &self.usage
    }

    pub fn update_measured_usage(&mut self, usage: StorageUsage) {
        self.usage = usage;
    }

    pub fn cleanup_preview(&self, buckets: &[String]) -> Result<CleanupPreview, StorageError> {
        let selected: Vec<String> = if buckets.is_empty() {
            vec![
                "apt_cache".to_string(),
                "git_build_cache".to_string(),
                "language_package_caches".to_string(),
                "simulation_temp".to_string(),
                "installer_staging".to_string(),
                "colab_staging".to_string(),
            ]
        } else {
            buckets.to_vec()
        };
        let mut plans = Vec::new();
        let mut total = 0u64;
        for b in &selected {
            let norm = b.trim().to_ascii_lowercase();
            let bytes = match norm.as_str() {
                "projects" | "results" | "simulation_results" | "backups" | "registry" => {
                    return Err(StorageError::ProtectedDataDeletionRefused(norm));
                }
                "podman_cache" => self.usage.podman_cache_bytes,
                "apt_cache" => self.usage.apt_cache_bytes,
                "git_build_cache" => self.usage.git_build_cache_bytes,
                "language_package_caches" | "package_cache" => self.usage.package_cache_bytes,
                "colab_staging" => self.usage.colab_staging_bytes,
                "simulation_temp" | "staging" => self.usage.staging_bytes,
                "installer_staging" => self.usage.installer_staging_bytes,
                other => {
                    return Err(StorageError::ProtectedDataDeletionRefused(
                        other.to_string(),
                    ))
                }
            };
            total = total.saturating_add(bytes);
            plans.push(CleanupBucketPlan {
                bucket: norm,
                reclaimable_bytes: bytes,
            });
        }
        Ok(CleanupPreview {
            buckets: plans,
            total_reclaimable_bytes: total,
            confirmation_required: true,
            protected_paths_untouched: vec![
                "projects".to_string(),
                "simulation_results".to_string(),
                "backups".to_string(),
                "registry".to_string(),
            ],
        })
    }

    pub fn execute_cleanup(
        &mut self,
        buckets: &[String],
        confirmed: bool,
    ) -> Result<CleanupOutcome, StorageError> {
        let preview = self.cleanup_preview(buckets)?;
        if !confirmed {
            return Err(StorageError::ProtectedDataDeletionRefused(
                "confirmation required (--confirm) before clearing cache buckets".to_string(),
            ));
        }
        let mut cleaned = Vec::new();
        let mut reclaimed = 0u64;
        for plan in preview.buckets {
            match plan.bucket.as_str() {
                "podman_cache" => self.usage.podman_cache_bytes = 0,
                "apt_cache" => self.usage.apt_cache_bytes = 0,
                "git_build_cache" => self.usage.git_build_cache_bytes = 0,
                "language_package_caches" | "package_cache" => self.usage.package_cache_bytes = 0,
                "colab_staging" => self.usage.colab_staging_bytes = 0,
                "simulation_temp" | "staging" => self.usage.staging_bytes = 0,
                "installer_staging" => self.usage.installer_staging_bytes = 0,
                _ => {}
            }
            reclaimed = reclaimed.saturating_add(plan.reclaimable_bytes);
            cleaned.push(plan.bucket);
        }
        Ok(CleanupOutcome {
            cleaned_buckets: cleaned,
            reclaimed_bytes: reclaimed,
            report_after: self.evaluate(),
        })
    }

    pub fn evaluate(&self) -> StorageBudgetReport {
        let used = self.usage.logical_cache_bytes();
        let remaining = BUDGET_BYTES.saturating_sub(used);
        let (severity, staging_allowed, message) = if used >= BUDGET_BYTES {
            (
                BudgetSeverity::Blocked,
                false,
                "Logical 50 GB cache/staging budget reached or exceeded; new staging is stopped."
                    .to_string(),
            )
        } else if used >= CRITICAL_THRESHOLD_BYTES {
            (
                BudgetSeverity::Critical,
                true,
                "Critical warning: logical cache/staging usage is at or above 45 GB.".to_string(),
            )
        } else if used >= WARN_THRESHOLD_BYTES {
            (
                BudgetSeverity::Warning,
                true,
                "Warning: logical cache/staging usage is at or above 40 GB.".to_string(),
            )
        } else {
            (
                BudgetSeverity::Normal,
                true,
                "Logical cache/staging usage is within budget.".to_string(),
            )
        };

        let buckets = vec![
            BucketStatus {
                name: "podman_cache".to_string(),
                used_bytes: self.usage.podman_cache_bytes,
                allocated_cap_bytes: CAP_PODMAN_CACHE_BYTES,
                over_allocation: self.usage.podman_cache_bytes > CAP_PODMAN_CACHE_BYTES,
            },
            BucketStatus {
                name: "apt_cache".to_string(),
                used_bytes: self.usage.apt_cache_bytes,
                allocated_cap_bytes: CAP_APT_CACHE_BYTES,
                over_allocation: self.usage.apt_cache_bytes > CAP_APT_CACHE_BYTES,
            },
            BucketStatus {
                name: "git_build_cache".to_string(),
                used_bytes: self.usage.git_build_cache_bytes,
                allocated_cap_bytes: CAP_GIT_BUILD_CACHE_BYTES,
                over_allocation: self.usage.git_build_cache_bytes > CAP_GIT_BUILD_CACHE_BYTES,
            },
            BucketStatus {
                name: "language_package_caches".to_string(),
                used_bytes: self.usage.package_cache_bytes,
                allocated_cap_bytes: CAP_LANG_PKG_CACHE_BYTES,
                over_allocation: self.usage.package_cache_bytes > CAP_LANG_PKG_CACHE_BYTES,
            },
            BucketStatus {
                name: "colab_staging".to_string(),
                used_bytes: self.usage.colab_staging_bytes,
                allocated_cap_bytes: CAP_COLAB_STAGING_BYTES,
                over_allocation: self.usage.colab_staging_bytes > CAP_COLAB_STAGING_BYTES,
            },
            BucketStatus {
                name: "simulation_temp".to_string(),
                used_bytes: self.usage.staging_bytes,
                allocated_cap_bytes: CAP_SIM_TEMP_BYTES,
                over_allocation: self.usage.staging_bytes > CAP_SIM_TEMP_BYTES,
            },
            BucketStatus {
                name: "installer_staging".to_string(),
                used_bytes: self.usage.installer_staging_bytes,
                allocated_cap_bytes: CAP_INSTALLER_STAGING_BYTES,
                over_allocation: self.usage.installer_staging_bytes > CAP_INSTALLER_STAGING_BYTES,
            },
        ];

        StorageBudgetReport {
            used_cache_bytes: used,
            budget_bytes: BUDGET_BYTES,
            remaining_bytes: remaining,
            headroom_bytes: CAP_HEADROOM_BYTES,
            severity,
            staging_allowed,
            message,
            buckets,
            wsl_vhdx_bytes: self.usage.wsl_vhdx_bytes,
            protected_user_data_bytes: self
                .usage
                .user_projects_bytes
                .saturating_add(self.usage.simulation_results_bytes),
        }
    }

    pub fn reserve_staging(
        &mut self,
        additional_staging_bytes: u64,
    ) -> Result<StorageBudgetReport, StorageError> {
        let current = self.usage.logical_cache_bytes();
        let projected = current.saturating_add(additional_staging_bytes);
        if projected > BUDGET_BYTES || current >= BUDGET_BYTES {
            return Err(StorageError::BudgetExceeded {
                used_bytes: current,
                requested_bytes: additional_staging_bytes,
                limit_bytes: BUDGET_BYTES,
            });
        }
        self.usage.staging_bytes = self
            .usage
            .staging_bytes
            .saturating_add(additional_staging_bytes);
        Ok(self.evaluate())
    }

    pub fn release_staging(&mut self, released_bytes: u64) -> StorageBudgetReport {
        self.usage.staging_bytes = self.usage.staging_bytes.saturating_sub(released_bytes);
        self.evaluate()
    }

    pub fn assert_never_auto_delete_user_data(target_kind: &str) -> Result<(), StorageError> {
        Err(StorageError::ProtectedDataDeletionRefused(
            target_kind.to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage_with_cache_gb(gb: u64) -> StorageUsage {
        StorageUsage {
            podman_cache_bytes: gb * GIB,
            user_projects_bytes: 20 * GIB,
            simulation_results_bytes: 15 * GIB,
            ..Default::default()
        }
    }

    #[test]
    fn verifies_eight_buckets_total_50gb_and_release_staging() {
        let bucket_sum = CAP_PODMAN_CACHE_BYTES
            + CAP_APT_CACHE_BYTES
            + CAP_GIT_BUILD_CACHE_BYTES
            + CAP_LANG_PKG_CACHE_BYTES
            + CAP_COLAB_STAGING_BYTES
            + CAP_SIM_TEMP_BYTES
            + CAP_INSTALLER_STAGING_BYTES
            + CAP_HEADROOM_BYTES;
        assert_eq!(bucket_sum, BUDGET_BYTES);

        let mut mgr = StorageManager::new(usage_with_cache_gb(48));
        assert!(mgr.reserve_staging(3 * GIB).is_err());
        let reserved = mgr.reserve_staging(GIB).unwrap();
        assert_eq!(reserved.severity, BudgetSeverity::Critical);
        let released = mgr.release_staging(GIB);
        assert_eq!(released.used_cache_bytes, 48 * GIB);
    }

    #[test]
    fn enforces_thresholds_at_40_45_50_gb() {
        assert_eq!(
            StorageManager::new(usage_with_cache_gb(10))
                .evaluate()
                .severity,
            BudgetSeverity::Normal
        );
        assert_eq!(
            StorageManager::new(usage_with_cache_gb(40))
                .evaluate()
                .severity,
            BudgetSeverity::Warning
        );
        assert_eq!(
            StorageManager::new(usage_with_cache_gb(45))
                .evaluate()
                .severity,
            BudgetSeverity::Critical
        );
        let blocked = StorageManager::new(usage_with_cache_gb(50)).evaluate();
        assert_eq!(blocked.severity, BudgetSeverity::Blocked);
        assert!(!blocked.staging_allowed);
    }
}
