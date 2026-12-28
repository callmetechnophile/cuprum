//! NATS JetStream event-bus abstraction with graceful local fallback.
//!
//! Canonical subjects:
//! - `cuprum.tools.{tool_id}.{event}`
//! - `cuprum.jobs.{state}`
//! - `cuprum.circuit.{project_id}.{event}`
//! - `cuprum.admin.requests.{state}`
//!
//! Uses loopback `127.0.0.1:4222` by default and degrades cleanly to a bounded
//! local ring buffer when NATS is disabled or unreachable.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Write;
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

const DEFAULT_LOCAL_RING_CAP: usize = 512;

fn sanitize_subject_token(raw: &str) -> String {
    raw.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[must_use]
pub fn tool_subject(tool_id: &str, event: &str) -> String {
    format!(
        "cuprum.tools.{}.{}",
        sanitize_subject_token(tool_id),
        sanitize_subject_token(event)
    )
}

#[must_use]
pub fn job_subject(state: &str) -> String {
    format!("cuprum.jobs.{}", sanitize_subject_token(state))
}

#[must_use]
pub fn circuit_subject(project_id: &str, event: &str) -> String {
    format!(
        "cuprum.circuit.{}.{}",
        sanitize_subject_token(project_id),
        sanitize_subject_token(event)
    )
}

#[must_use]
pub fn admin_request_subject(state: &str) -> String {
    format!("cuprum.admin.requests.{}", sanitize_subject_token(state))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NatsEvent {
    pub event_id: Uuid,
    pub subject: String,
    pub source: String,
    pub payload_json: String,
    pub emitted_at: Timestamp,
}

impl NatsEvent {
    #[must_use]
    pub fn new(subject: String, source: &str, payload_json: String) -> Self {
        Self {
            event_id: Uuid::new_v4(),
            subject,
            source: source.to_string(),
            payload_json,
            emitted_at: Timestamp::now(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishOutcome {
    pub event_id: Uuid,
    pub subject: String,
    pub delivered_remote: bool,
    pub fallback_buffered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NatsJetStreamConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub connect_timeout_ms: u64,
    pub fallback_capacity: usize,
}

impl Default for NatsJetStreamConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_string(),
            port: 4222,
            connect_timeout_ms: 500,
            fallback_capacity: DEFAULT_LOCAL_RING_CAP,
        }
    }
}

pub trait EventBus: Send + Sync {
    fn publish(&self, event: NatsEvent) -> PublishOutcome;
    fn recent_fallback_events(&self) -> Vec<NatsEvent>;
}

/// Minimal NATS JetStream TCP publisher with automatic bounded local ring fallback.
#[derive(Debug, Clone)]
pub struct NatsJetStreamBus {
    config: NatsJetStreamConfig,
    fallback: Arc<Mutex<VecDeque<NatsEvent>>>,
}

impl NatsJetStreamBus {
    #[must_use]
    pub fn new(config: NatsJetStreamConfig) -> Self {
        Self {
            config,
            fallback: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    #[must_use]
    pub fn local_fallback_only(capacity: usize) -> Self {
        Self::new(NatsJetStreamConfig {
            enabled: false,
            fallback_capacity: capacity.max(1),
            ..NatsJetStreamConfig::default()
        })
    }

    fn try_publish_tcp(&self, event: &NatsEvent) -> bool {
        if !self.config.enabled {
            return false;
        }
        let addr = format!("{}:{}", self.config.host, self.config.port);
        let Ok(mut stream) = TcpStream::connect(addr) else {
            return false;
        };
        let timeout = Duration::from_millis(self.config.connect_timeout_ms.max(50))
            .min(Duration::from_secs(5));
        let _ = stream.set_write_timeout(Some(timeout));
        let Ok(body) = serde_json::to_vec(event) else {
            return false;
        };
        let header = format!("PUB {} {}\r\n", event.subject, body.len());
        stream.write_all(header.as_bytes()).is_ok()
            && stream.write_all(&body).is_ok()
            && stream.write_all(b"\r\n").is_ok()
            && stream.flush().is_ok()
    }
}

impl EventBus for NatsJetStreamBus {
    fn publish(&self, event: NatsEvent) -> PublishOutcome {
        let remote = self.try_publish_tcp(&event);
        if !remote {
            let cap = self.config.fallback_capacity.max(1);
            let mut ring = self.fallback.lock().unwrap();
            while ring.len() >= cap {
                ring.pop_front();
            }
            ring.push_back(event.clone());
        }
        PublishOutcome {
            event_id: event.event_id,
            subject: event.subject,
            delivered_remote: remote,
            fallback_buffered: !remote,
        }
    }

    fn recent_fallback_events(&self) -> Vec<NatsEvent> {
        self.fallback.lock().unwrap().iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_canonical_subjects_and_buffers_when_offline() {
        assert_eq!(
            tool_subject("verilator", "run.done"),
            "cuprum.tools.verilator.run_done"
        );
        assert_eq!(job_subject("completed"), "cuprum.jobs.completed");
        assert_eq!(
            circuit_subject("proj/1", "tick"),
            "cuprum.circuit.proj_1.tick"
        );
        assert_eq!(
            admin_request_subject("pending"),
            "cuprum.admin.requests.pending"
        );

        let bus = NatsJetStreamBus::local_fallback_only(2);
        let o1 = bus.publish(NatsEvent::new(
            tool_subject("ngspice", "started"),
            "cuprum",
            "{}".into(),
        ));
        let o2 = bus.publish(NatsEvent::new(
            job_subject("running"),
            "cuprum",
            "{}".into(),
        ));
        let o3 = bus.publish(NatsEvent::new(
            admin_request_subject("approved"),
            "admin",
            "{}".into(),
        ));
        assert!(!o1.delivered_remote && o1.fallback_buffered);
        assert!(!o2.delivered_remote && o2.fallback_buffered);
        assert!(!o3.delivered_remote && o3.fallback_buffered);

        let recent = bus.recent_fallback_events();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].subject, "cuprum.jobs.running");
        assert_eq!(recent[1].subject, "cuprum.admin.requests.approved");
    }
}
