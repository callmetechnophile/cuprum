//! Structured audit and telemetry logging for Cuprum.

use chrono::{DateTime, Utc};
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
    pub timestamp: DateTime<Utc>,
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
            timestamp: Utc::now(),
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
            serde_json::json!({"count": 138}),
        );
        assert_eq!(log.events().len(), 1);
        assert_eq!(log.events()[0].component, "registry");
    }
}
