//! Authoritative H0 domain contracts for Cuprum HPC.
//!
//! This crate intentionally defines pure contracts only (types, invariants,
//! validation logic, state machines, protocol envelopes, and the scheduler
//! adapter boundary trait). Controller binaries, node-agent daemons, live
//! OpenPBS execution, MCP servers, and installers belong to later H1-H8 tracks.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use thiserror::Error;
use uuid::Uuid;

/// Wire and schema contract version for H0 HPC artifacts.
pub const PROTOCOL_VERSION: &str = "hpc.v1";

/// Maximum telemetry samples allowed in a single batch (`ADR-011`).
pub const MAX_TELEMETRY_SAMPLES_PER_BATCH: usize = 256;

/// Sensitive host paths that must never be exposed inside workload bind mounts.
const FORBIDDEN_HOST_MOUNT_ROOTS: &[&str] = &[
    "/",
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/lib",
    "/lib64",
    "/proc",
    "/root",
    "/run/podman",
    "/sbin",
    "/sys",
    "/usr",
    "/var/run/docker.sock",
];

/// Domain contract validation error.
/// Formats raw bytes as lowercase hexadecimal (`2 * bytes.len()` chars).
#[must_use]
pub fn encode_lower_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Formats raw digest bytes with the canonical `sha256:` prefix.
#[must_use]
pub fn format_sha256_digest(bytes: &[u8]) -> String {
    format!("sha256:{}", encode_lower_hex(bytes))
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ContractError {
    #[error("unsupported protocol/schema version: expected `{expected}`, got `{actual}`")]
    UnsupportedProtocolVersion { expected: String, actual: String },

    #[error("invalid sha256 digest reference: {0}")]
    InvalidDigest(String),

    #[error("invalid cluster manifest: {0}")]
    InvalidManifest(String),

    #[error("invalid execution policy: {0}")]
    InvalidPolicy(String),

    #[error("unsafe bind mount: {0}")]
    InvalidMount(String),

    #[error("invalid job state transition from {from} to {to}")]
    InvalidStateTransition { from: HpcJobState, to: HpcJobState },

    #[error("command envelope expired before evaluation")]
    CommandExpired,

    #[error("replay detected for idempotency key `{0}`")]
    CommandReplayDetected(String),

    #[error("invalid timestamp ordering: `expires_at` must be after `issued_at`")]
    InvalidTimestampOrder,

    #[error(
        "non-monotonic sequence number for boot `{boot_id}`: last={last}, received={received}"
    )]
    NonMonotonicSequence {
        boot_id: Uuid,
        last: u64,
        received: u64,
    },

    #[error("invalid resource vector or quality invariant: {0}")]
    InvalidResourceVector(String),

    #[error("scheduler contract error: {0}")]
    Scheduler(String),
}

/// Validates a lowercase `sha256:<64 hex chars>` reference.
#[must_use]
pub fn is_valid_sha256_ref(value: &str) -> bool {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_absolute_clean_path(path: &str, label: &str) -> Result<(), ContractError> {
    if !path.starts_with('/') {
        return Err(ContractError::InvalidMount(format!(
            "{label} must be an absolute path: `{path}`"
        )));
    }
    if path.contains('\0') {
        return Err(ContractError::InvalidMount(format!(
            "{label} contains NUL byte"
        )));
    }
    if path.split('/').any(|seg| seg == "..") {
        return Err(ContractError::InvalidMount(format!(
            "{label} must not contain parent traversal `..`: `{path}`"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Cluster Manifest (`cluster-manifest.schema.json`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostRole {
    Control,
    Login,
    Execution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuArch {
    Amd64,
    Arm64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageSourcePolicy {
    PinnedDistroOrVendor,
    SiteMirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageDriver {
    Overlay,
    FuseOverlayfs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityProvider {
    SitePamNss,
    SssdLdap,
    OidcMapped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerSpec {
    #[serde(rename = "type")]
    pub scheduler_type: String,
    pub version: String,
    pub server_host: String,
    pub authoritative: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostSpec {
    pub node_id: Uuid,
    pub hostname: String,
    pub role: HostRole,
    pub os_distro: String,
    pub arch: CpuArch,
    pub package_source_policy: PackageSourcePolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueSpec {
    pub name: String,
    pub enabled: bool,
    pub started: bool,
    pub max_walltime_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VnodeSpec {
    pub name: String,
    pub node_id: Uuid,
    pub cpus: u32,
    pub memory_mb: u64,
    pub gpus: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_labels: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeSpec {
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_podman_version: Option<String>,
    pub require_user_namespaces: bool,
    pub allow_privileged: bool,
    pub storage_driver: StorageDriver,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageSpec {
    pub controller_db_storage_type: String,
    pub shared_project_mount: String,
    pub scratch_root: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkPolicySpec {
    pub default_container_network: String,
    pub agent_transport: String,
    pub allowed_agent_ports: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentitySpec {
    pub submission_mode: String,
    pub identity_provider: IdentityProvider,
    pub mtls_ca_fingerprint_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterManifest {
    pub schema_version: String,
    pub cluster_id: Uuid,
    pub cluster_name: String,
    pub scheduler: SchedulerSpec,
    pub hosts: Vec<HostSpec>,
    pub queues: Vec<QueueSpec>,
    pub vnodes: Vec<VnodeSpec>,
    pub runtime: RuntimeSpec,
    pub storage: StorageSpec,
    pub network_policy: NetworkPolicySpec,
    pub identity: IdentitySpec,
}

impl ClusterManifest {
    /// Fail-closed validation of H0 architectural, security, and storage invariants.
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.schema_version != PROTOCOL_VERSION {
            return Err(ContractError::UnsupportedProtocolVersion {
                expected: PROTOCOL_VERSION.to_string(),
                actual: self.schema_version.clone(),
            });
        }
        if self.cluster_name.trim().is_empty() || self.cluster_name.len() > 128 {
            return Err(ContractError::InvalidManifest(
                "cluster_name must be 1..=128 non-empty characters".into(),
            ));
        }
        if self.scheduler.scheduler_type != "openpbs" {
            return Err(ContractError::InvalidManifest(format!(
                "only `openpbs` is authorized in H0, got `{}`",
                self.scheduler.scheduler_type
            )));
        }
        if !self.scheduler.authoritative {
            return Err(ContractError::InvalidManifest(
                "scheduler.authoritative must be true (ADR-009)".into(),
            ));
        }
        if self.scheduler.version.trim().is_empty() || self.scheduler.server_host.trim().is_empty()
        {
            return Err(ContractError::InvalidManifest(
                "scheduler.version and scheduler.server_host must be non-empty".into(),
            ));
        }

        if self.hosts.is_empty() {
            return Err(ContractError::InvalidManifest(
                "hosts must contain at least one host".into(),
            ));
        }
        let mut node_ids = HashSet::new();
        let mut hostnames = HashSet::new();
        let mut has_control = false;
        for host in &self.hosts {
            if host.hostname.trim().is_empty() || host.os_distro.trim().is_empty() {
                return Err(ContractError::InvalidManifest(
                    "host hostname and os_distro must be non-empty".into(),
                ));
            }
            if !node_ids.insert(host.node_id) {
                return Err(ContractError::InvalidManifest(format!(
                    "duplicate host node_id `{}`",
                    host.node_id
                )));
            }
            if !hostnames.insert(host.hostname.clone()) {
                return Err(ContractError::InvalidManifest(format!(
                    "duplicate hostname `{}`",
                    host.hostname
                )));
            }
            if host.role == HostRole::Control {
                has_control = true;
            }
        }
        if !has_control {
            return Err(ContractError::InvalidManifest(
                "cluster must declare at least one `control` host".into(),
            ));
        }

        if self.queues.is_empty() {
            return Err(ContractError::InvalidManifest(
                "queues must contain at least one queue".into(),
            ));
        }
        let mut queue_names = HashSet::new();
        for q in &self.queues {
            if q.name.trim().is_empty() || !queue_names.insert(q.name.clone()) {
                return Err(ContractError::InvalidManifest(format!(
                    "invalid or duplicate queue name `{}`",
                    q.name
                )));
            }
            if q.max_walltime_secs < 60 {
                return Err(ContractError::InvalidManifest(format!(
                    "queue `{}` max_walltime_secs must be >= 60",
                    q.name
                )));
            }
        }

        if self.vnodes.is_empty() {
            return Err(ContractError::InvalidManifest(
                "vnodes must contain at least one vnode".into(),
            ));
        }
        for v in &self.vnodes {
            if v.name.trim().is_empty() || v.cpus == 0 || v.memory_mb < 256 {
                return Err(ContractError::InvalidManifest(format!(
                    "invalid vnode `{}` capacity declaration",
                    v.name
                )));
            }
        }

        if self.runtime.engine != "rootless_podman" {
            return Err(ContractError::InvalidManifest(format!(
                "runtime.engine must be `rootless_podman`, got `{}`",
                self.runtime.engine
            )));
        }
        if !self.runtime.require_user_namespaces {
            return Err(ContractError::InvalidManifest(
                "runtime.require_user_namespaces must be true".into(),
            ));
        }
        if self.runtime.allow_privileged {
            return Err(ContractError::InvalidManifest(
                "runtime.allow_privileged must be false".into(),
            ));
        }

        if self.storage.controller_db_storage_type != "local_block" {
            return Err(ContractError::InvalidManifest(format!(
                "controller SQLite storage must be `local_block` (ADR-011), rejected `{}`",
                self.storage.controller_db_storage_type
            )));
        }
        validate_absolute_clean_path(&self.storage.shared_project_mount, "shared_project_mount")?;
        validate_absolute_clean_path(&self.storage.scratch_root, "scratch_root")?;

        if self.network_policy.default_container_network != "none" {
            return Err(ContractError::InvalidManifest(
                "network_policy.default_container_network must be `none`".into(),
            ));
        }
        if self.network_policy.agent_transport != "grpc_mtls" {
            return Err(ContractError::InvalidManifest(
                "network_policy.agent_transport must be `grpc_mtls`".into(),
            ));
        }
        if self.network_policy.allowed_agent_ports.is_empty()
            || self
                .network_policy
                .allowed_agent_ports
                .iter()
                .any(|&p| p < 1024)
        {
            return Err(ContractError::InvalidManifest(
                "network_policy.allowed_agent_ports must contain non-privileged ports (>= 1024)"
                    .into(),
            ));
        }

        if self.identity.submission_mode != "per_user" {
            return Err(ContractError::InvalidManifest(
                "identity.submission_mode must be `per_user` (ADR-009)".into(),
            ));
        }
        if !is_valid_sha256_ref(&self.identity.mtls_ca_fingerprint_sha256) {
            return Err(ContractError::InvalidDigest(
                self.identity.mtls_ca_fingerprint_sha256.clone(),
            ));
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Workload, Resource Separation & Job State (`hpc-workload.schema.json`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceQuality {
    SchedulerConfirmed,
    Measured,
    Estimated,
    Stale,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredQuantity {
    pub value: Option<u64>,
    pub quality: ResourceQuality,
    pub unit: String,
    #[serde(default)]
    pub measured_at: Option<Timestamp>,
    #[serde(default)]
    pub source: Option<String>,
}

impl MeasuredQuantity {
    /// Constructs an explicit unknown quantity (`value: None`), never coercing to `0`.
    #[must_use]
    pub fn unknown(unit: impl Into<String>) -> Self {
        Self {
            value: None,
            quality: ResourceQuality::Unknown,
            unit: unit.into(),
            measured_at: None,
            source: None,
        }
    }

    pub fn validate(&self) -> Result<(), ContractError> {
        if self.unit.trim().is_empty() {
            return Err(ContractError::InvalidResourceVector(
                "measured quantity unit cannot be empty".into(),
            ));
        }
        if self.quality == ResourceQuality::Unknown && self.value.is_some() {
            return Err(ContractError::InvalidResourceVector(
                "unknown resource quality must not carry a fabricated numeric value".into(),
            ));
        }
        if self.quality != ResourceQuality::Unknown && self.value.is_none() {
            return Err(ContractError::InvalidResourceVector(format!(
                "quality `{:?}` requires a non-null numeric value",
                self.quality
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceVector {
    pub cpu_cores: u64,
    pub memory_bytes: u64,
    pub gpu_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scratch_bytes: Option<u64>,
}

impl ResourceVector {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.cpu_cores == 0 || self.memory_bytes == 0 {
            return Err(ContractError::InvalidResourceVector(
                "requested cpu_cores and memory_bytes must be >= 1".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredResourceVector {
    pub cpu_cores: MeasuredQuantity,
    pub memory_bytes: MeasuredQuantity,
    pub gpu_count: MeasuredQuantity,
}

impl MeasuredResourceVector {
    pub fn validate(&self) -> Result<(), ContractError> {
        self.cpu_cores.validate()?;
        self.memory_bytes.validate()?;
        self.gpu_count.validate()?;
        Ok(())
    }
}

/// Strictly separates Requested, SchedulerAllocated, ObservedUsed, Reserved, and Available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceView {
    pub requested: ResourceVector,
    pub scheduler_allocated: MeasuredResourceVector,
    pub observed_used: MeasuredResourceVector,
    pub reserved: MeasuredResourceVector,
    pub available: MeasuredResourceVector,
}

impl ResourceView {
    pub fn validate(&self) -> Result<(), ContractError> {
        self.requested.validate()?;
        self.scheduler_allocated.validate()?;
        self.observed_used.validate()?;
        self.reserved.validate()?;
        self.available.validate()?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkMode {
    None,
    JustifiedBridge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindMountSpec {
    pub host_path: String,
    pub container_path: String,
    pub read_only: bool,
}

impl BindMountSpec {
    pub fn validate(&self) -> Result<(), ContractError> {
        validate_absolute_clean_path(&self.host_path, "mount.host_path")?;
        validate_absolute_clean_path(&self.container_path, "mount.container_path")?;
        let trimmed = self.host_path.trim_end_matches('/');
        let normalized = if trimmed.is_empty() { "/" } else { trimmed };
        for forbidden in FORBIDDEN_HOST_MOUNT_ROOTS {
            if normalized == *forbidden
                || (*forbidden != "/"
                    && normalized.starts_with(&format!("{forbidden}/"))
                    && !normalized.starts_with("/etc/ssl/certs"))
            {
                return Err(ContractError::InvalidMount(format!(
                    "host path `{}` targets restricted host root `{forbidden}`",
                    self.host_path
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootlessPodmanJobPolicy {
    pub rootless: bool,
    pub privileged: bool,
    pub cap_drop_all: bool,
    pub no_new_privileges: bool,
    pub network_mode: NetworkMode,
    pub mounts: Vec<BindMountSpec>,
}

impl RootlessPodmanJobPolicy {
    pub fn validate(&self) -> Result<(), ContractError> {
        if !self.rootless {
            return Err(ContractError::InvalidPolicy(
                "rootless must be true (ADR-009)".into(),
            ));
        }
        if self.privileged {
            return Err(ContractError::InvalidPolicy(
                "privileged containers are forbidden".into(),
            ));
        }
        if !self.cap_drop_all || !self.no_new_privileges {
            return Err(ContractError::InvalidPolicy(
                "cap_drop_all and no_new_privileges must both be true".into(),
            ));
        }
        for mount in &self.mounts {
            mount.validate()?;
        }
        Ok(())
    }
}

/// Canonical 11-state normalized HPC workload lifecycle (`hpc-workload.schema.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HpcJobState {
    Submitted,
    Pending,
    Configuring,
    Running,
    Completing,
    Completed,
    Failed,
    Cancelled,
    Timeout,
    NodeFailed,
    Unknown,
}

impl fmt::Display for HpcJobState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Submitted => "submitted",
            Self::Pending => "pending",
            Self::Configuring => "configuring",
            Self::Running => "running",
            Self::Completing => "completing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Timeout => "timeout",
            Self::NodeFailed => "node_failed",
            Self::Unknown => "unknown",
        };
        f.write_str(s)
    }
}

impl HpcJobState {
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::Timeout | Self::NodeFailed
        )
    }

    #[must_use]
    const fn rank(self) -> Option<u8> {
        match self {
            Self::Submitted => Some(0),
            Self::Pending => Some(1),
            Self::Configuring => Some(2),
            Self::Running => Some(3),
            Self::Completing => Some(4),
            Self::Completed | Self::Failed | Self::Cancelled | Self::Timeout | Self::NodeFailed => {
                Some(5)
            }
            Self::Unknown => None,
        }
    }

    /// Enforces monotonic forward progression. Terminal states are immutable.
    /// Transitioning out of `Unknown` requires explicit reconciliation from scheduler state.
    pub fn transition_to(
        self,
        next: Self,
        explicit_reconciliation: bool,
    ) -> Result<Self, ContractError> {
        if self == next {
            return Ok(next);
        }
        if self.is_terminal() {
            return Err(ContractError::InvalidStateTransition {
                from: self,
                to: next,
            });
        }
        if next == Self::Unknown {
            return Ok(Self::Unknown);
        }
        if self == Self::Unknown {
            return if explicit_reconciliation {
                Ok(next)
            } else {
                Err(ContractError::InvalidStateTransition {
                    from: self,
                    to: next,
                })
            };
        }
        match (self.rank(), next.rank()) {
            (Some(from_r), Some(to_r)) if to_r > from_r => Ok(next),
            _ => Err(ContractError::InvalidStateTransition {
                from: self,
                to: next,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SubmissionIdempotencyKey(String);

impl SubmissionIdempotencyKey {
    pub fn new(raw: impl Into<String>) -> Result<Self, ContractError> {
        let s = raw.into();
        let trimmed = s.trim();
        if trimmed.len() != s.len()
            || s.len() < 8
            || s.len() > 128
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err(ContractError::InvalidManifest(format!(
                "invalid submission idempotency key `{s}`"
            )));
        }
        Ok(Self(s))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SchedulerJobId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerJobRecord {
    pub pbs_job_id: Option<String>,
    pub raw_pbs_state: Option<String>,
    pub normalized_state: HpcJobState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HpcWorkloadContract {
    pub schema_version: String,
    pub workload_id: Uuid,
    pub cluster_id: Uuid,
    pub submitting_user: String,
    pub submission_idempotency_key: SubmissionIdempotencyKey,
    pub tool_id: String,
    pub image_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walltime_secs: Option<u64>,
    pub resource_view: ResourceView,
    pub execution_policy: RootlessPodmanJobPolicy,
    pub scheduler_job: SchedulerJobRecord,
}

impl HpcWorkloadContract {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.schema_version != PROTOCOL_VERSION {
            return Err(ContractError::UnsupportedProtocolVersion {
                expected: PROTOCOL_VERSION.to_string(),
                actual: self.schema_version.clone(),
            });
        }
        if self.submitting_user.trim().is_empty() || self.tool_id.trim().is_empty() {
            return Err(ContractError::InvalidManifest(
                "submitting_user and tool_id must be non-empty".into(),
            ));
        }
        if !is_valid_sha256_ref(&self.image_digest) {
            return Err(ContractError::InvalidDigest(self.image_digest.clone()));
        }
        self.resource_view.validate()?;
        self.execution_policy.validate()?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Authoritative Scheduler Boundary Trait (`ADR-009`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerCapabilities {
    pub scheduler_type: String,
    pub version: String,
    pub supports_per_user_submission: bool,
    pub supports_gpu_resources: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HpcJobSubmissionSpec {
    pub workload_id: Uuid,
    pub submitting_user: String,
    pub idempotency_key: SubmissionIdempotencyKey,
    pub queue: String,
    pub walltime_secs: u64,
    pub requested_resources: ResourceVector,
    pub image_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllocationSpec {
    pub allocation_id: Uuid,
    pub pbs_job_id: String,
    pub assigned_vnodes: Vec<String>,
    pub allocated_resources: MeasuredResourceVector,
}

/// Authoritative OpenPBS scheduler contract implemented in later tracks (H2).
pub trait SchedulerAdapter: Send + Sync {
    fn discover_capabilities(&self) -> Result<SchedulerCapabilities, ContractError>;
    fn list_partitions_or_queues(&self) -> Result<Vec<QueueSpec>, ContractError>;
    fn list_nodes(&self) -> Result<Vec<VnodeSpec>, ContractError>;
    fn submit_job(&self, spec: &HpcJobSubmissionSpec) -> Result<SchedulerJobRecord, ContractError>;
    fn get_job(&self, job_id: &SchedulerJobId) -> Result<SchedulerJobRecord, ContractError>;
    fn list_jobs(
        &self,
        submitting_user: Option<&str>,
    ) -> Result<Vec<SchedulerJobRecord>, ContractError>;
    fn cancel_job(
        &self,
        job_id: &SchedulerJobId,
        requesting_user: &str,
    ) -> Result<SchedulerJobRecord, ContractError>;
    fn get_allocation(
        &self,
        job_id: &SchedulerJobId,
    ) -> Result<Option<AllocationSpec>, ContractError>;
    fn reconcile(
        &self,
        known_keys: &[SubmissionIdempotencyKey],
    ) -> Result<Vec<SchedulerJobRecord>, ContractError>;
}

// ---------------------------------------------------------------------------
// Controller <-> Node Agent Protocol (`controller-agent-protocol.schema.json`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentHealth {
    Healthy,
    Degraded,
    Stale,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetrySource {
    Agent,
    Scheduler,
    Runtime,
    Os,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetryQuality {
    Measured,
    Estimated,
    Stale,
    Unknown,
}

/// Closed allowlisted node-agent RPC methods (`ADR-010`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRpcMethod {
    CollectInventory,
    QueryHealth,
    InspectRuntime,
    PrepareStaging,
    CheckAllocationUsage,
    CleanupOrphanedContainer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandStatus {
    Succeeded,
    Rejected,
    Expired,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetrySample {
    pub metric_name: String,
    pub value: Option<f64>,
    pub unit: String,
    pub source: TelemetrySource,
    pub quality: TelemetryQuality,
    pub measured_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CommandArgValue {
    Bool(bool),
    Int(i64),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentRequest {
    pub node_id: Uuid,
    pub hostname: String,
    pub bootstrap_token_id: Uuid,
    pub csr_pem_sha256: String,
    pub agent_version: String,
    pub issued_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentResponse {
    pub agent_id: Uuid,
    pub node_id: Uuid,
    pub cert_sha256: String,
    pub expires_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotationRequest {
    pub agent_id: Uuid,
    pub node_id: Uuid,
    pub current_cert_sha256: String,
    pub new_csr_sha256: String,
    pub requested_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevocationRecord {
    pub agent_id: Uuid,
    pub cert_sha256: String,
    pub reason: String,
    pub revoked_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeartbeatMessage {
    pub agent_id: Uuid,
    pub node_id: Uuid,
    pub boot_id: Uuid,
    pub sequence_number: u64,
    pub agent_version: String,
    pub capability_generation: u64,
    pub health: AgentHealth,
    pub timestamp: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryBatchMessage {
    pub agent_id: Uuid,
    pub node_id: Uuid,
    pub boot_id: Uuid,
    pub sequence_number: u64,
    pub gap_detected: bool,
    pub samples: Vec<TelemetrySample>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandEnvelope {
    pub command_id: Uuid,
    pub target_agent_id: Uuid,
    pub rpc_method: AgentRpcMethod,
    pub idempotency_key: SubmissionIdempotencyKey,
    pub issued_at: Timestamp,
    pub expires_at: Timestamp,
    pub arguments: BTreeMap<String, CommandArgValue>,
}

impl CommandEnvelope {
    /// Rejects malformed timestamp ordering, expired commands, or replayed keys (`ADR-010`).
    pub fn validate_freshness(
        &self,
        now: Timestamp,
        seen_keys: &HashSet<String>,
    ) -> Result<(), ContractError> {
        if self.expires_at <= self.issued_at {
            return Err(ContractError::InvalidTimestampOrder);
        }
        if now >= self.expires_at {
            return Err(ContractError::CommandExpired);
        }
        if seen_keys.contains(self.idempotency_key.as_str()) {
            return Err(ContractError::CommandReplayDetected(
                self.idempotency_key.as_str().to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandResult {
    pub command_id: Uuid,
    pub agent_id: Uuid,
    pub status: CommandStatus,
    #[serde(default)]
    pub error_message: Option<String>,
    pub completed_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProtocolMessage {
    EnrollmentRequest(EnrollmentRequest),
    EnrollmentResponse(EnrollmentResponse),
    RotationRequest(RotationRequest),
    RevocationRecord(RevocationRecord),
    Heartbeat(HeartbeatMessage),
    TelemetryBatch(TelemetryBatchMessage),
    CommandEnvelope(CommandEnvelope),
    CommandResult(CommandResult),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtocolEnvelope {
    pub protocol_version: String,
    pub cluster_id: Uuid,
    pub message: ProtocolMessage,
}

impl ProtocolEnvelope {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(ContractError::UnsupportedProtocolVersion {
                expected: PROTOCOL_VERSION.to_string(),
                actual: self.protocol_version.clone(),
            });
        }
        match &self.message {
            ProtocolMessage::EnrollmentRequest(req) => {
                if !is_valid_sha256_ref(&req.csr_pem_sha256) {
                    return Err(ContractError::InvalidDigest(req.csr_pem_sha256.clone()));
                }
            }
            ProtocolMessage::EnrollmentResponse(resp) => {
                if !is_valid_sha256_ref(&resp.cert_sha256) {
                    return Err(ContractError::InvalidDigest(resp.cert_sha256.clone()));
                }
            }
            ProtocolMessage::RotationRequest(rot) => {
                if !is_valid_sha256_ref(&rot.current_cert_sha256)
                    || !is_valid_sha256_ref(&rot.new_csr_sha256)
                {
                    return Err(ContractError::InvalidDigest(
                        "rotation certificate or CSR digest invalid".into(),
                    ));
                }
            }
            ProtocolMessage::RevocationRecord(rev) => {
                if !is_valid_sha256_ref(&rev.cert_sha256) {
                    return Err(ContractError::InvalidDigest(rev.cert_sha256.clone()));
                }
            }
            ProtocolMessage::Heartbeat(hb) => {
                if hb.sequence_number == 0 || hb.capability_generation == 0 {
                    return Err(ContractError::InvalidManifest(
                        "heartbeat sequence_number and capability_generation must be >= 1".into(),
                    ));
                }
            }
            ProtocolMessage::TelemetryBatch(batch) => {
                if batch.sequence_number == 0 {
                    return Err(ContractError::InvalidManifest(
                        "telemetry_batch sequence_number must be >= 1".into(),
                    ));
                }
                if batch.samples.len() > MAX_TELEMETRY_SAMPLES_PER_BATCH {
                    return Err(ContractError::InvalidManifest(format!(
                        "telemetry_batch exceeds max samples ({MAX_TELEMETRY_SAMPLES_PER_BATCH})"
                    )));
                }
            }
            ProtocolMessage::CommandEnvelope(cmd) => {
                if cmd.expires_at <= cmd.issued_at {
                    return Err(ContractError::InvalidTimestampOrder);
                }
            }
            ProtocolMessage::CommandResult(_) => {}
        }
        Ok(())
    }
}

/// Validates monotonic sequence numbers per agent `boot_id`, returning `gap_detected`.
pub fn validate_monotonic_sequence(
    last_boot: Option<Uuid>,
    last_seq: Option<u64>,
    boot_id: Uuid,
    sequence_number: u64,
) -> Result<bool, ContractError> {
    if sequence_number == 0 {
        return Err(ContractError::NonMonotonicSequence {
            boot_id,
            last: last_seq.unwrap_or(0),
            received: 0,
        });
    }
    match (last_boot, last_seq) {
        (Some(prev_boot), Some(prev_seq)) if prev_boot == boot_id => {
            if sequence_number <= prev_seq {
                return Err(ContractError::NonMonotonicSequence {
                    boot_id,
                    last: prev_seq,
                    received: sequence_number,
                });
            }
            Ok(sequence_number > prev_seq + 1)
        }
        _ => Ok(false),
    }
}

// ---------------------------------------------------------------------------
// Persistence Entity Contracts (`hpc-persistence-entities.schema.json`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistenceEntityType {
    Cluster,
    Node,
    AgentIdentity,
    NodeCapability,
    ResourceSample,
    Workload,
    SchedulerJob,
    Allocation,
    ExecutionAttempt,
    Artifact,
    ProvenanceRecord,
    AuditEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistenceEntityEnvelope {
    pub schema_version: String,
    pub cluster_id: Uuid,
    pub entity_type: PersistenceEntityType,
    pub record: Value,
}

impl PersistenceEntityEnvelope {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.schema_version != PROTOCOL_VERSION {
            return Err(ContractError::UnsupportedProtocolVersion {
                expected: PROTOCOL_VERSION.to_string(),
                actual: self.schema_version.clone(),
            });
        }
        let id_str = self
            .record
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ContractError::InvalidManifest("persistence record missing UUID string `id`".into())
            })?;
        Uuid::parse_str(id_str).map_err(|_| {
            ContractError::InvalidManifest(format!("persistence record `id` not UUID: `{id_str}`"))
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLUSTER_VALID_JSON: &str =
        include_str!("../../../../../tests/fixtures/hpc/h0/cluster_manifest_valid.json");
    const CLUSTER_NFS_INVALID_JSON: &str =
        include_str!("../../../../../tests/fixtures/hpc/h0/cluster_manifest_nfs_invalid.json");
    const WORKLOAD_VALID_JSON: &str =
        include_str!("../../../../../tests/fixtures/hpc/h0/workload_valid.json");
    const WORKLOAD_UNPINNED_INVALID_JSON: &str =
        include_str!("../../../../../tests/fixtures/hpc/h0/workload_unpinned_image_invalid.json");
    const PROTOCOL_CMD_VALID_JSON: &str =
        include_str!("../../../../../tests/fixtures/hpc/h0/protocol_command_valid.json");
    const PROTOCOL_SHELL_INVALID_JSON: &str =
        include_str!("../../../../../tests/fixtures/hpc/h0/protocol_shell_exec_invalid.json");
    const PROTOCOL_HB_VALID_JSON: &str =
        include_str!("../../../../../tests/fixtures/hpc/h0/protocol_heartbeat_valid.json");
    const PERSISTENCE_PROV_VALID_JSON: &str =
        include_str!("../../../../../tests/fixtures/hpc/h0/persistence_provenance_valid.json");

    #[test]
    fn cluster_manifest_valid_fixture_passes() {
        let manifest: ClusterManifest = serde_json::from_str(CLUSTER_VALID_JSON).unwrap();
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn cluster_manifest_rejects_nfs_controller_db() {
        let manifest: ClusterManifest = serde_json::from_str(CLUSTER_NFS_INVALID_JSON).unwrap();
        let err = manifest.validate().unwrap_err();
        assert!(matches!(err, ContractError::InvalidManifest(_)));
    }

    #[test]
    fn workload_valid_fixture_preserves_unknown_without_zero_coercion() {
        let workload: HpcWorkloadContract = serde_json::from_str(WORKLOAD_VALID_JSON).unwrap();
        assert!(workload.validate().is_ok());
        assert_eq!(
            workload.resource_view.observed_used.cpu_cores.quality,
            ResourceQuality::Unknown
        );
        assert_eq!(workload.resource_view.observed_used.cpu_cores.value, None);
    }

    #[test]
    fn workload_rejects_unpinned_image_tag() {
        let workload: HpcWorkloadContract =
            serde_json::from_str(WORKLOAD_UNPINNED_INVALID_JSON).unwrap();
        let err = workload.validate().unwrap_err();
        assert!(matches!(err, ContractError::InvalidDigest(_)));
    }

    #[test]
    fn protocol_valid_fixtures_pass_and_shell_exec_rejected() {
        let cmd: ProtocolEnvelope = serde_json::from_str(PROTOCOL_CMD_VALID_JSON).unwrap();
        assert!(cmd.validate().is_ok());

        let hb: ProtocolEnvelope = serde_json::from_str(PROTOCOL_HB_VALID_JSON).unwrap();
        assert!(hb.validate().is_ok());

        assert!(serde_json::from_str::<ProtocolEnvelope>(PROTOCOL_SHELL_INVALID_JSON).is_err());
    }

    #[test]
    fn persistence_fixture_validates() {
        let env: PersistenceEntityEnvelope =
            serde_json::from_str(PERSISTENCE_PROV_VALID_JSON).unwrap();
        assert!(env.validate().is_ok());
    }

    #[test]
    fn job_state_machine_enforces_monotonic_terminal_rules() {
        let s = HpcJobState::Submitted;
        let s = s.transition_to(HpcJobState::Pending, false).unwrap();
        let s = s.transition_to(HpcJobState::Running, false).unwrap();
        let s = s.transition_to(HpcJobState::Completed, false).unwrap();
        assert!(s.is_terminal());

        // Terminal states cannot revert or transition anywhere else.
        assert!(matches!(
            s.transition_to(HpcJobState::Pending, false),
            Err(ContractError::InvalidStateTransition { .. })
        ));
        assert!(matches!(
            s.transition_to(HpcJobState::Failed, true),
            Err(ContractError::InvalidStateTransition { .. })
        ));

        // Backward non-terminal transition is rejected.
        assert!(matches!(
            HpcJobState::Running.transition_to(HpcJobState::Pending, false),
            Err(ContractError::InvalidStateTransition { .. })
        ));

        // Exiting Unknown requires explicit reconciliation flag.
        assert!(HpcJobState::Unknown
            .transition_to(HpcJobState::Running, false)
            .is_err());
        assert_eq!(
            HpcJobState::Unknown
                .transition_to(HpcJobState::Running, true)
                .unwrap(),
            HpcJobState::Running
        );
    }

    #[test]
    fn command_envelope_checks_expiry_and_replay() {
        let cmd: ProtocolEnvelope = serde_json::from_str(PROTOCOL_CMD_VALID_JSON).unwrap();
        let ProtocolMessage::CommandEnvelope(env) = cmd.message else {
            panic!("expected command envelope");
        };

        let before_expiry: Timestamp = "2026-12-21T12:01:00Z".parse().unwrap();
        let after_expiry: Timestamp = "2026-12-21T12:06:00Z".parse().unwrap();

        let empty_seen = HashSet::new();
        assert!(env.validate_freshness(before_expiry, &empty_seen).is_ok());

        assert_eq!(
            env.validate_freshness(after_expiry, &empty_seen),
            Err(ContractError::CommandExpired)
        );

        let mut replayed = HashSet::new();
        replayed.insert(env.idempotency_key.as_str().to_string());
        assert!(matches!(
            env.validate_freshness(before_expiry, &replayed),
            Err(ContractError::CommandReplayDetected(_))
        ));
    }

    #[test]
    fn monotonic_sequence_detects_gaps_and_rejects_replays() {
        let boot = Uuid::new_v4();
        assert!(!validate_monotonic_sequence(None, None, boot, 1).unwrap());
        assert!(!validate_monotonic_sequence(Some(boot), Some(1), boot, 2).unwrap());
        assert!(validate_monotonic_sequence(Some(boot), Some(2), boot, 5).unwrap());
        assert!(matches!(
            validate_monotonic_sequence(Some(boot), Some(5), boot, 4),
            Err(ContractError::NonMonotonicSequence { .. })
        ));
    }

    #[test]
    fn unknown_quantity_cannot_fabricate_zero() {
        let bad = MeasuredQuantity {
            value: Some(0),
            quality: ResourceQuality::Unknown,
            unit: "cores".into(),
            measured_at: None,
            source: None,
        };
        assert!(matches!(
            bad.validate(),
            Err(ContractError::InvalidResourceVector(_))
        ));
        assert!(MeasuredQuantity::unknown("cores").validate().is_ok());
    }

    #[test]
    fn bind_mount_rejects_host_root_and_traversal() {
        let traversal = BindMountSpec {
            host_path: "/srv/cuprum/../etc/shadow".into(),
            container_path: "/workspace".into(),
            read_only: true,
        };
        assert!(matches!(
            traversal.validate(),
            Err(ContractError::InvalidMount(_))
        ));

        let podman_sock = BindMountSpec {
            host_path: "/run/podman/podman.sock".into(),
            container_path: "/run/podman.sock".into(),
            read_only: false,
        };
        assert!(matches!(
            podman_sock.validate(),
            Err(ContractError::InvalidMount(_))
        ));
    }
}
