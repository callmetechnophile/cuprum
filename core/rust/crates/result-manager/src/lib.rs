//! Simulation result artifact collection, actual resource recording, and provenance.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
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
    pub completed_at: Timestamp,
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

pub fn compute_file_sha256(path: &Path) -> Result<String, ResultError> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

pub fn collect_directory_artifacts(
    root: &Path,
    max_files: usize,
) -> Result<(Vec<ArtifactRecord>, u64), ResultError> {
    let mut artifacts = Vec::new();
    let mut total_bytes = 0u64;
    if !root.exists() {
        return Ok((artifacts, 0));
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut sorted: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        sorted.sort();
        for p in sorted {
            if artifacts.len() >= max_files {
                break;
            }
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                let size_bytes = p.metadata().map(|m| m.len()).unwrap_or(0);
                let sha256 = compute_file_sha256(&p).ok();
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                total_bytes = total_bytes.saturating_add(size_bytes);
                artifacts.push(ArtifactRecord {
                    name: rel,
                    path: p,
                    size_bytes,
                    sha256,
                });
            }
        }
    }
    Ok((artifacts, total_bytes))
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
            completed_at: Timestamp::now(),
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
