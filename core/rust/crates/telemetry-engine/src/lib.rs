//! Structured audit and telemetry logging for Cuprum.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetryLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryEvent {
    pub timestamp: Timestamp,
    pub level: TelemetryLevel,
    pub component: String,
    pub message: String,
    pub metadata: serde_json::Value,
}

#[derive(Debug, Default)]
pub struct TelemetryLog {
    events: Vec<TelemetryEvent>,
}

impl TelemetryLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(
        &mut self,
        level: TelemetryLevel,
        component: impl Into<String>,
        message: impl Into<String>,
        metadata: serde_json::Value,
    ) {
        self.events.push(TelemetryEvent {
            timestamp: Timestamp::now(),
            level,
            component: component.into(),
            message: message.into(),
            metadata,
        });
    }

    pub fn events(&self) -> &[TelemetryEvent] {
        &self.events
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStage {
    Submitted,
    DependencyResolution,
    ArchitecturePreflight,
    Provisioning,
    ContainerStart,
    Execution,
    ArtifactCollection,
    Completion,
    Failure,
}

impl ExecutionStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::DependencyResolution => "dependency_resolution",
            Self::ArchitecturePreflight => "architecture_preflight",
            Self::Provisioning => "provisioning",
            Self::ContainerStart => "container_start",
            Self::Execution => "execution",
            Self::ArtifactCollection => "artifact_collection",
            Self::Completion => "completion",
            Self::Failure => "failure",
        }
    }

    pub fn from_wire_str(raw: &str) -> Self {
        match raw {
            "submitted" => Self::Submitted,
            "dependency_resolution" => Self::DependencyResolution,
            "architecture_preflight" => Self::ArchitecturePreflight,
            "provisioning" => Self::Provisioning,
            "container_start" => Self::ContainerStart,
            "execution" => Self::Execution,
            "artifact_collection" => Self::ArtifactCollection,
            "completion" => Self::Completion,
            _ => Self::Failure,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionTraceSpan {
    pub job_id: String,
    pub execution_id: String,
    pub stage: ExecutionStage,
    pub status: String,
    pub detail: String,
    pub duration_ms: Option<u64>,
    pub timestamp: Timestamp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructuredExecutionLog {
    pub job_id: String,
    pub execution_id: String,
    pub tool_id: String,
    pub level: TelemetryLevel,
    pub stream: String,
    pub message: String,
    pub timestamp: Timestamp,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExecutionMetricsSample {
    pub job_id: String,
    pub execution_id: String,
    pub tool_id: String,
    pub queue_wait_ms: Option<u64>,
    pub run_duration_ms: Option<u64>,
    pub peak_ram_mb: Option<u64>,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub artifact_bytes: u64,
    pub artifact_count: usize,
    pub exit_code: i32,
    pub measured: bool,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObservabilitySummary {
    pub total_traces: usize,
    pub total_logs: usize,
    pub total_metrics: usize,
    pub succeeded_runs: usize,
    pub failed_runs: usize,
    pub retention_max_logs: usize,
    pub retention_max_traces: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_structured_events() {
        let mut log = TelemetryLog::new();
        log.record(
            TelemetryLevel::Info,
            "registry",
            "Loaded catalog",
            serde_json::json!({"count": 137}),
        );
        assert_eq!(log.events().len(), 1);
        assert_eq!(log.events()[0].component, "registry");
    }

    #[test]
    fn p1_7_execution_stage_roundtrip() {
        let stages = [
            ExecutionStage::Submitted,
            ExecutionStage::DependencyResolution,
            ExecutionStage::ArchitecturePreflight,
            ExecutionStage::Provisioning,
            ExecutionStage::ContainerStart,
            ExecutionStage::Execution,
            ExecutionStage::ArtifactCollection,
            ExecutionStage::Completion,
            ExecutionStage::Failure,
        ];
        for st in stages {
            assert_eq!(ExecutionStage::from_wire_str(st.as_str()), st);
        }
    }
}
