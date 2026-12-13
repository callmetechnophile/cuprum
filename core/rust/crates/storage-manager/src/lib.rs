//! Logical 50 GB cache and temporary staging budget enforcement.
//!
//! Enforces:
//! - Warn at 40 GB
//! - Critical warning at 45 GB
//! - Stop new staging at 50 GB
//! - Never automatically delete user projects or simulation results.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const GIB: u64 = 1024 * 1024 * 1024;
pub const BUDGET_BYTES: u64 = 50 * GIB;
pub const WARN_THRESHOLD_BYTES: u64 = 40 * GIB;
pub const CRITICAL_THRESHOLD_BYTES: u64 = 45 * GIB;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageUsage {
    pub podman_cache_bytes: u64,
    pub package_cache_bytes: u64,
    pub staging_bytes: u64,
    pub user_projects_bytes: u64,
    pub simulation_results_bytes: u64,
}

impl StorageUsage {
    /// Total bytes counted against the 50 GB logical cache/staging budget.
    pub fn logical_cache_bytes(&self) -> u64 {
        self.podman_cache_bytes
            .saturating_add(self.package_cache_bytes)
            .saturating_add(self.staging_bytes)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageBudgetReport {
    pub used_cache_bytes: u64,
    pub budget_bytes: u64,
    pub remaining_bytes: u64,
    pub severity: BudgetSeverity,
    pub staging_allowed: bool,
    pub message: String,
    pub protected_user_data_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct StorageManager {
    usage: StorageUsage,
}

impl StorageManager {
    pub fn new(usage: StorageUsage) -> Self {
        Self { usage }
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

        StorageBudgetReport {
            used_cache_bytes: used,
            budget_bytes: BUDGET_BYTES,
            remaining_bytes: remaining,
            severity,
            staging_allowed,
            message,
            protected_user_data_bytes: self
                .usage
                .user_projects_bytes
                .saturating_add(self.usage.simulation_results_bytes),
        }
    }

    /// Checks whether `additional_staging_bytes` can be staged without exceeding 50 GB.
    pub fn reserve_staging(&mut self, additional_staging_bytes: u64) -> Result<StorageBudgetReport, StorageError> {
        let current = self.usage.logical_cache_bytes();
        let projected = current.saturating_add(additional_staging_bytes);
        if projected > BUDGET_BYTES || current >= BUDGET_BYTES {
            return Err(StorageError::BudgetExceeded {
                used_bytes: current,
                requested_bytes: additional_staging_bytes,
                limit_bytes: BUDGET_BYTES,
            });
        }
        self.usage.staging_bytes = self.usage.staging_bytes.saturating_add(additional_staging_bytes);
        Ok(self.evaluate())
    }

    /// Explicitly refuses automated deletion of user projects or simulation outputs.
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
            package_cache_bytes: 0,
            staging_bytes: 0,
            user_projects_bytes: 20 * GIB,
            simulation_results_bytes: 15 * GIB,
        }
    }

    #[test]
    fn enforces_thresholds_at_40_45_50_gb() {
        let normal = StorageManager::new(usage_with_cache_gb(10)).evaluate();
        assert_eq!(normal.severity, BudgetSeverity::Normal);
        assert!(normal.staging_allowed);

        let warn = StorageManager::new(usage_with_cache_gb(40)).evaluate();
        assert_eq!(warn.severity, BudgetSeverity::Warning);
        assert!(warn.staging_allowed);

        let critical = StorageManager::new(usage_with_cache_gb(45)).evaluate();
        assert_eq!(critical.severity, BudgetSeverity::Critical);
        assert!(critical.staging_allowed);

        let blocked = StorageManager::new(usage_with_cache_gb(50)).evaluate();
        assert_eq!(blocked.severity, BudgetSeverity::Blocked);
        assert!(!blocked.staging_allowed);
    }

    #[test]
    fn blocks_staging_over_50gb_and_ignores_user_projects_in_budget() {
        let mut mgr = StorageManager::new(usage_with_cache_gb(48));
        assert!(mgr.reserve_staging(3 * GIB).is_err());
        let report = mgr.reserve_staging(1 * GIB).expect("49 GB fits under 50 GB");
        assert_eq!(report.severity, BudgetSeverity::Critical);
        assert_eq!(report.protected_user_data_bytes, 35 * GIB);
    }
}
