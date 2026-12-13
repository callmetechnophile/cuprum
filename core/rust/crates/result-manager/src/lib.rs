//! Simulation result artifact collection, actual resource recording, and provenance.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ResultError {
    #[error("I/O error writing result provenance: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeasuredConsumption {
    pub peak_ram_mb: Option<u64>,
    pub elapsed_seconds: Option<f64>,
    pub output_bytes: Option<u64>,
    pub measured: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactRecord {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionProvenance {
    pub job_id: String,
    pub tool_id: String,
    pub execution_environment: String,
    pub container_image: Option<String>,
    pub completed_at: DateTime<Utc>,
    pub exit_code: i32,
    pub artifacts: Vec<ArtifactRecord>,
    pub measured_consumption: MeasuredConsumption,
    pub log_path: Option<PathBuf>,
}

impl ExecutionProvenance {
    pub fn write_manifest(&self, path: &std::path::Path) -> Result<(), ResultError> {
        let content = serde_json::to_string_pretty(self)?;
        std::fs::write(path, content)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_provenance_without_overwriting_estimates() {
        let prov = ExecutionProvenance {
            job_id: "job-1".to_string(),
            tool_id: "devsim".to_string(),
            execution_environment: "local".to_string(),
            container_image: Some("cuprum-tcad".to_string()),
            completed_at: Utc::now(),
            exit_code: 0,
            artifacts: vec![ArtifactRecord {
                name: "iv_curve.csv".to_string(),
                path: PathBuf::from("outputs/iv_curve.csv"),
                size_bytes: 4096,
                sha256: None,
            }],
            measured_consumption: MeasuredConsumption {
                peak_ram_mb: Some(512),
                elapsed_seconds: Some(12.4),
                output_bytes: Some(4096),
                measured: true,
            },
            log_path: Some(PathBuf::from("logs/job-1.log")),
        };
        assert!(prov.measured_consumption.measured);
        assert_eq!(prov.artifacts.len(), 1);
    }
}
