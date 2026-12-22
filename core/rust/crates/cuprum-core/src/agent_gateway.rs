//! M3 — Provider-Neutral Agent Gateway & ACL-Filtered Context Interface.
//!
//! Security & privacy architecture (`docs/architecture/agent-gateway.md`):
//! - User-supplied provider API keys are encrypted at rest with `security_manager::MasterKeyStore`
//!   (AES-256-GCM + AAD) and NEVER logged, stored in M2 graph nodes, or returned in CLI/IPC output.
//! - Context sent to any agent session is strictly assembled through M2 (`SqliteGraphContextStore`)
//!   within the caller's authorized project scope.
//! - Requested tool calls are allowlisted and policy-checked through M1 (`evaluate_and_record_mutation`).
//! - Bounded retries, explicit timeouts, rate-limit backoff, malformed-output rejection, and
//!   cooperative cancellation prevent runaway provider calls.

use crate::graph_context::{
    FactKind, GraphContextBackend, GraphEntityKind, SqliteGraphContextStore, UpsertGraphNodeInput,
};
use crate::mutation_policy::{
    declared_tool_capabilities, evaluate_and_record_mutation, ActionRiskLevel,
    EvaluateMutationInput,
};
use crate::projects::{get_active_project_for_actor, get_project_for_actor, ProjectRecord};
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::{redact_secrets, EncryptedCredential, MasterKeyStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

const FORBIDDEN_AGENT_TOOLS: &[&str] = &[
    "raw_shell",
    "shell_exec",
    "bash",
    "sh",
    "sudo_exec",
    "arbitrary_root",
    "bypass_policy",
];

#[derive(Debug, Error)]
pub enum AgentGatewayError {
    #[error("SQLite error in agent gateway: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in agent gateway: {0}")]
    Json(#[from] serde_json::Error),
    #[error("credential store / crypto error: {0}")]
    Crypto(#[from] security_manager::CryptoError),
    #[error("access denied or policy violation: {0}")]
    AccessDenied(String),
    #[error("invalid agent gateway request: {0}")]
    InvalidInput(String),
    #[error("provider `{provider}` error ({kind}): {message}")]
    ProviderFailure {
        provider: String,
        kind: String,
        message: String,
        retryable: bool,
    },
    #[error("agent invocation cancelled")]
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenAi,
    Anthropic,
    Gemini,
    LocalOllama,
    MockTest,
}

impl ProviderKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::LocalOllama => "local_ollama",
            Self::MockTest => "mock_test",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, AgentGatewayError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" | "open_ai" => Ok(Self::OpenAi),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" | "google_gemini" => Ok(Self::Gemini),
            "local_ollama" | "ollama" => Ok(Self::LocalOllama),
            "mock_test" | "mock" => Ok(Self::MockTest),
            other => Err(AgentGatewayError::InvalidInput(format!(
                "unsupported provider `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCapabilities {
    pub provider: ProviderKind,
    pub model_id: String,
    pub context_window_tokens: u32,
    pub supports_structured_tools: bool,
    pub supports_streaming: bool,
    pub max_output_tokens: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCredentialMetadata {
    pub credential_id: String,
    pub owner_user_id: String,
    pub provider: ProviderKind,
    pub label: String,
    pub masked_preview: String,
    pub key_sha256: String,
    pub key_reference: String,
    pub status: String,
    pub validated_at: Option<String>,
    pub rotated_from_id: Option<String>,
    pub revoked_at: Option<String>,
    pub expires_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentPreferenceRecord {
    pub scope_key: String,
    pub owner_user_id: String,
    pub project_id: Option<String>,
    pub provider: ProviderKind,
    pub model_id: String,
    pub credential_id: Option<String>,
    pub allowed_providers: Vec<String>,
    pub allowed_models: Vec<String>,
    pub max_output_tokens: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionRecord {
    pub session_id: String,
    pub owner_user_id: String,
    pub project_id: String,
    pub provider: ProviderKind,
    pub model_id: String,
    pub credential_id: String,
    pub status: String,
    pub cancelled: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentContextSnippet {
    pub node_id: String,
    pub entity_kind: String,
    pub label: String,
    pub fact_kind: String,
    pub provenance_source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentContextRequest {
    pub project_id: String,
    pub prompt: String,
    pub model_id: String,
    pub max_output_tokens: u32,
    pub timeout_ms: u64,
    pub context_snippets: Vec<AgentContextSnippet>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypedAgentToolCall {
    pub tool_or_op: String,
    pub capability: String,
    pub risk_level: ActionRiskLevel,
    pub target: String,
    pub idempotency_key: Option<String>,
    pub approval_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TokenCostUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentAdapterOutput {
    pub message_text: String,
    pub tool_calls: Vec<TypedAgentToolCall>,
    pub usage: TokenCostUsage,
    pub provider_request_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentToolOutcome {
    pub tool_or_op: String,
    pub capability: String,
    pub allowed: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentInvocationResult {
    pub session_id: String,
    pub project_id: String,
    pub provider: ProviderKind,
    pub model_id: String,
    pub message_text: String,
    pub context_node_ids: Vec<String>,
    pub tool_outcomes: Vec<AgentToolOutcome>,
    pub usage: TokenCostUsage,
    pub provenance_event_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentProvenanceEntry {
    pub event_id: i64,
    pub session_id: String,
    pub project_id: String,
    pub owner_user_id: String,
    pub provider: ProviderKind,
    pub model_id: String,
    pub prompt_sha256: String,
    pub context_node_ids: Vec<String>,
    pub tool_calls: Vec<AgentToolOutcome>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_cost_usd: f64,
    pub status: String,
    pub error_detail: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct CancellationHandle {
    cancelled: Arc<AtomicBool>,
}

impl CancellationHandle {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Provider-neutral abstraction implemented by live HTTP and test adapters.
pub trait AgentProviderAdapter {
    fn provider_kind(&self) -> ProviderKind;
    fn capabilities(&self, model_id: &str) -> ModelCapabilities;
    fn validate_key_live(&self, api_key: &str, timeout_ms: u64) -> Result<(), AgentGatewayError>;
    fn invoke(
        &self,
        api_key: &str,
        req: &AgentContextRequest,
        cancel: &CancellationHandle,
    ) -> Result<AgentAdapterOutput, AgentGatewayError>;
}

/// OpenAI-compatible Chat Completions HTTPS adapter backed by `ureq`.
pub struct OpenAiCompatibleAdapter {
    pub provider: ProviderKind,
    pub base_url: String,
}

impl OpenAiCompatibleAdapter {
    #[must_use]
    pub fn new(provider: ProviderKind, base_url: impl Into<String>) -> Self {
        Self {
            provider,
            base_url: base_url.into(),
        }
    }
}

impl AgentProviderAdapter for OpenAiCompatibleAdapter {
    fn provider_kind(&self) -> ProviderKind {
        self.provider
    }

    fn capabilities(&self, model_id: &str) -> ModelCapabilities {
        let context_window_tokens = match self.provider {
            ProviderKind::Gemini => 1_000_000,
            ProviderKind::Anthropic => 200_000,
            ProviderKind::OpenAi => 128_000,
            ProviderKind::LocalOllama | ProviderKind::MockTest => 32_768,
        };
        ModelCapabilities {
            provider: self.provider,
            model_id: model_id.to_string(),
            context_window_tokens,
            supports_structured_tools: true,
            supports_streaming: false,
            max_output_tokens: 4096,
        }
    }

    fn validate_key_live(&self, api_key: &str, timeout_ms: u64) -> Result<(), AgentGatewayError> {
        if api_key.trim().len() < 8 {
            return Err(AgentGatewayError::InvalidInput(
                "API key rejected: minimum length not met".into(),
            ));
        }
        let url = format!("{}/models", self.base_url.trim_end_matches('/'));
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_millis(timeout_ms.clamp(250, 30_000)))
            .build();
        let resp = agent
            .get(&url)
            .set("Authorization", &format!("Bearer {}", api_key.trim()))
            .call();
        match resp {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(401 | 403, _)) => Err(AgentGatewayError::AccessDenied(
                "provider rejected credential (HTTP 401/403)".into(),
            )),
            Err(ureq::Error::Status(429, _)) => Err(AgentGatewayError::ProviderFailure {
                provider: self.provider.as_str().into(),
                kind: "rate_limited".into(),
                message: "provider rate-limited key probe".into(),
                retryable: true,
            }),
            Err(e) => Err(AgentGatewayError::ProviderFailure {
                provider: self.provider.as_str().into(),
                kind: "transport_error".into(),
                message: redact_secrets(&e.to_string()),
                retryable: true,
            }),
        }
    }

    fn invoke(
        &self,
        api_key: &str,
        req: &AgentContextRequest,
        cancel: &CancellationHandle,
    ) -> Result<AgentAdapterOutput, AgentGatewayError> {
        if cancel.is_cancelled() {
            return Err(AgentGatewayError::Cancelled);
        }
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let context_summary: String = req
            .context_snippets
            .iter()
            .map(|c| {
                format!(
                    "[{}:{}] {} ({})",
                    c.entity_kind, c.node_id, c.label, c.fact_kind
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let body = serde_json::json!({
            "model": req.model_id,
            "max_tokens": req.max_output_tokens,
            "messages": [
                { "role": "system", "content": format!("Project {} ACL-filtered context:\n{}", req.project_id, context_summary) },
                { "role": "user", "content": req.prompt }
            ]
        });

        let body_str = serde_json::to_string(&body)?;
        let timeout = Duration::from_millis(req.timeout_ms.clamp(250, 60_000));
        let agent = ureq::AgentBuilder::new().timeout(timeout).build();
        let resp = agent
            .post(&url)
            .set("Authorization", &format!("Bearer {}", api_key.trim()))
            .set("Content-Type", "application/json")
            .send_string(&body_str)
            .map_err(|e| match e {
                ureq::Error::Status(429, _) => AgentGatewayError::ProviderFailure {
                    provider: self.provider.as_str().into(),
                    kind: "rate_limit".into(),
                    message: "HTTP 429 rate limited".into(),
                    retryable: true,
                },
                ureq::Error::Status(code, _) if code >= 500 => AgentGatewayError::ProviderFailure {
                    provider: self.provider.as_str().into(),
                    kind: "upstream_5xx".into(),
                    message: format!("HTTP {code} upstream failure"),
                    retryable: true,
                },
                ureq::Error::Status(code, _) => AgentGatewayError::ProviderFailure {
                    provider: self.provider.as_str().into(),
                    kind: "http_error".into(),
                    message: format!("HTTP {code} rejected request"),
                    retryable: false,
                },
                other => AgentGatewayError::ProviderFailure {
                    provider: self.provider.as_str().into(),
                    kind: "network_or_timeout".into(),
                    message: redact_secrets(&other.to_string()),
                    retryable: true,
                },
            })?;

        if cancel.is_cancelled() {
            return Err(AgentGatewayError::Cancelled);
        }
        let raw_body = resp
            .into_string()
            .map_err(|e| AgentGatewayError::ProviderFailure {
                provider: self.provider.as_str().into(),
                kind: "malformed_output".into(),
                message: format!("failed reading provider body: {e}"),
                retryable: false,
            })?;
        let json: serde_json::Value =
            serde_json::from_str(&raw_body).map_err(|e| AgentGatewayError::ProviderFailure {
                provider: self.provider.as_str().into(),
                kind: "malformed_output".into(),
                message: format!("invalid provider JSON body: {e}"),
                retryable: false,
            })?;

        let content = json
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentGatewayError::ProviderFailure {
                provider: self.provider.as_str().into(),
                kind: "malformed_output".into(),
                message: "missing choices[0].message.content in provider response".into(),
                retryable: false,
            })?;
        let prompt_tok = json
            .pointer("/usage/prompt_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let comp_tok = json
            .pointer("/usage/completion_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        Ok(AgentAdapterOutput {
            message_text: redact_secrets(content),
            tool_calls: Vec::new(),
            usage: TokenCostUsage {
                input_tokens: prompt_tok,
                output_tokens: comp_tok,
                estimated_cost_usd: ((prompt_tok + comp_tok) as f64) * 0.000_002,
            },
            provider_request_id: json
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("live-resp")
                .to_string(),
        })
    }
}

#[derive(Debug, Clone)]
pub enum MockBehavior {
    Success {
        reply: String,
        tool_calls: Vec<TypedAgentToolCall>,
    },
    Timeout,
    RateLimitedNTimes {
        failures: usize,
        eventual_reply: String,
    },
    MalformedOutput,
    CancelMidFlight,
}

/// Deterministic mock adapter for timeout, rate-limit, malformed output, and cancellation tests.
pub struct MockProviderAdapter {
    pub provider: ProviderKind,
    pub behavior: MockBehavior,
    attempts: std::sync::atomic::AtomicUsize,
}

impl MockProviderAdapter {
    #[must_use]
    pub fn new(provider: ProviderKind, behavior: MockBehavior) -> Self {
        Self {
            provider,
            behavior,
            attempts: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

impl AgentProviderAdapter for MockProviderAdapter {
    fn provider_kind(&self) -> ProviderKind {
        self.provider
    }

    fn capabilities(&self, model_id: &str) -> ModelCapabilities {
        ModelCapabilities {
            provider: self.provider,
            model_id: model_id.to_string(),
            context_window_tokens: 32_768,
            supports_structured_tools: true,
            supports_streaming: false,
            max_output_tokens: 4096,
        }
    }

    fn validate_key_live(&self, api_key: &str, _timeout_ms: u64) -> Result<(), AgentGatewayError> {
        if api_key.trim().len() < 8 {
            return Err(AgentGatewayError::InvalidInput(
                "credential shorter than minimum length".into(),
            ));
        }
        Ok(())
    }

    fn invoke(
        &self,
        api_key: &str,
        req: &AgentContextRequest,
        cancel: &CancellationHandle,
    ) -> Result<AgentAdapterOutput, AgentGatewayError> {
        if cancel.is_cancelled() {
            return Err(AgentGatewayError::Cancelled);
        }
        if api_key.trim().is_empty() {
            return Err(AgentGatewayError::AccessDenied(
                "missing decrypted key".into(),
            ));
        }
        let n = self.attempts.fetch_add(1, Ordering::SeqCst);
        match &self.behavior {
            MockBehavior::Success { reply, tool_calls } => Ok(AgentAdapterOutput {
                message_text: format!("{reply} [context_nodes={}]", req.context_snippets.len()),
                tool_calls: tool_calls.clone(),
                usage: TokenCostUsage {
                    input_tokens: 120 + (req.context_snippets.len() as u64 * 16),
                    output_tokens: 64,
                    estimated_cost_usd: 0.0004,
                },
                provider_request_id: format!("mock-req-{n}"),
            }),
            MockBehavior::Timeout => Err(AgentGatewayError::ProviderFailure {
                provider: self.provider.as_str().into(),
                kind: "timeout".into(),
                message: format!("request timed out after {}ms", req.timeout_ms),
                retryable: false,
            }),
            MockBehavior::RateLimitedNTimes {
                failures,
                eventual_reply,
            } => {
                if n < *failures {
                    Err(AgentGatewayError::ProviderFailure {
                        provider: self.provider.as_str().into(),
                        kind: "rate_limit".into(),
                        message: "429 too many requests".into(),
                        retryable: true,
                    })
                } else {
                    Ok(AgentAdapterOutput {
                        message_text: eventual_reply.clone(),
                        tool_calls: Vec::new(),
                        usage: TokenCostUsage {
                            input_tokens: 90,
                            output_tokens: 45,
                            estimated_cost_usd: 0.0003,
                        },
                        provider_request_id: format!("mock-retry-{n}"),
                    })
                }
            }
            MockBehavior::MalformedOutput => Err(AgentGatewayError::ProviderFailure {
                provider: self.provider.as_str().into(),
                kind: "malformed_output".into(),
                message: "provider returned non-JSON garbage".into(),
                retryable: false,
            }),
            MockBehavior::CancelMidFlight => {
                cancel.cancel();
                Err(AgentGatewayError::Cancelled)
            }
        }
    }
}

#[must_use]
pub fn mask_secret_preview(raw_secret: &str) -> String {
    let trimmed = raw_secret.trim();
    if trimmed.len() <= 8 {
        return "****".into();
    }
    let prefix: String = trimmed.chars().take(4).collect();
    let suffix: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}...{suffix}")
}

fn resolve_proj(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
) -> Result<ProjectRecord, AgentGatewayError> {
    match project_name_or_id {
        Some(target) => get_project_for_actor(conn, actor, target)
            .map_err(|e| AgentGatewayError::AccessDenied(e.to_string()))?
            .ok_or_else(|| {
                AgentGatewayError::AccessDenied(format!("project `{target}` not accessible"))
            }),
        None => get_active_project_for_actor(conn, actor)
            .map_err(|e| AgentGatewayError::AccessDenied(e.to_string()))?
            .ok_or_else(|| {
                AgentGatewayError::AccessDenied("no active project selected for actor".into())
            }),
    }
}

fn row_to_cred(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentCredentialMetadata> {
    let prov_s: String = r.get(2)?;
    Ok(AgentCredentialMetadata {
        credential_id: r.get(0)?,
        owner_user_id: r.get(1)?,
        provider: ProviderKind::parse(&prov_s).unwrap_or(ProviderKind::OpenAi),
        label: r.get(3)?,
        masked_preview: r.get(4)?,
        key_sha256: r.get(5)?,
        key_reference: r.get(6)?,
        status: r.get(7)?,
        validated_at: r.get(8)?,
        rotated_from_id: r.get(9)?,
        revoked_at: r.get(10)?,
        expires_at: r.get(11)?,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
    })
}

pub fn add_agent_credential(
    conn: &Connection,
    key_store: &MasterKeyStore,
    actor: &str,
    provider: ProviderKind,
    label: &str,
    raw_secret: &str,
    expires_at: Option<&str>,
) -> Result<AgentCredentialMetadata, AgentGatewayError> {
    let secret = raw_secret.trim();
    if secret.len() < 8 {
        return Err(AgentGatewayError::InvalidInput(
            "credential secret must be at least 8 characters".into(),
        ));
    }
    let field = format!("agent_gateway:{actor}:{}", provider.as_str());
    let enc = key_store.encrypt_field(&field, secret.as_bytes())?;
    let enc_json = serde_json::to_string(&enc)?;
    let key_sha256 = hpc_contracts::encode_lower_hex(&Sha256::digest(secret.as_bytes()));
    let masked = mask_secret_preview(secret);
    let cred_id = format!("agk_{}", Uuid::new_v4().simple());
    let now = Timestamp::now().to_string();

    conn.execute(
        "INSERT INTO agent_credentials (
            credential_id, owner_user_id, provider, label, masked_preview,
            key_sha256, encrypted_envelope_json, key_reference, status,
            validated_at, rotated_from_id, revoked_at, expires_at, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active', NULL, NULL, NULL, ?9, ?10, ?10)",
        params![
            cred_id,
            actor,
            provider.as_str(),
            label,
            masked,
            key_sha256,
            enc_json,
            enc.key_reference,
            expires_at,
            now,
        ],
    )?;

    conn.query_row(
        "SELECT credential_id, owner_user_id, provider, label, masked_preview,
                key_sha256, key_reference, status, validated_at, rotated_from_id,
                revoked_at, expires_at, created_at, updated_at
         FROM agent_credentials WHERE credential_id = ?1",
        params![cred_id],
        row_to_cred,
    )
    .map_err(Into::into)
}

pub fn list_agent_credentials(
    conn: &Connection,
    actor: &str,
    provider: Option<ProviderKind>,
) -> Result<Vec<AgentCredentialMetadata>, AgentGatewayError> {
    let prov = provider.map(|p| p.as_str().to_string());
    let mut stmt = conn.prepare(
        "SELECT credential_id, owner_user_id, provider, label, masked_preview,
                key_sha256, key_reference, status, validated_at, rotated_from_id,
                revoked_at, expires_at, created_at, updated_at
         FROM agent_credentials
         WHERE owner_user_id = ?1 AND (?2 IS NULL OR provider = ?2)
         ORDER BY created_at DESC",
    )?;
    let rows = stmt
        .query_map(params![actor, prov], row_to_cred)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_decrypted_credential(
    conn: &Connection,
    key_store: &MasterKeyStore,
    actor: &str,
    credential_id: &str,
) -> Result<(AgentCredentialMetadata, security_manager::ProtectedSecret), AgentGatewayError> {
    let row: Option<(AgentCredentialMetadata, String)> = conn
        .query_row(
            "SELECT credential_id, owner_user_id, provider, label, masked_preview,
                    key_sha256, key_reference, status, validated_at, rotated_from_id,
                    revoked_at, expires_at, created_at, updated_at, encrypted_envelope_json
             FROM agent_credentials WHERE credential_id = ?1 AND owner_user_id = ?2",
            params![credential_id, actor],
            |r| Ok((row_to_cred(r)?, r.get(14)?)),
        )
        .optional()?;
    let Some((meta, enc_json)) = row else {
        return Err(AgentGatewayError::AccessDenied(format!(
            "credential `{credential_id}` not found for actor"
        )));
    };
    if meta.revoked_at.is_some() || meta.status != "active" {
        return Err(AgentGatewayError::AccessDenied(format!(
            "credential `{credential_id}` is revoked or inactive"
        )));
    }
    let now = Timestamp::now().to_string();
    if let Some(ref exp) = meta.expires_at {
        if !exp.trim().is_empty() && exp.as_str() <= now.as_str() {
            return Err(AgentGatewayError::AccessDenied(format!(
                "credential `{credential_id}` has expired"
            )));
        }
    }
    let enc: EncryptedCredential = serde_json::from_str(&enc_json)?;
    let field = format!("agent_gateway:{actor}:{}", meta.provider.as_str());
    let plain = key_store.decrypt_field(&field, &enc)?;
    Ok((meta, plain))
}

pub fn validate_agent_credential(
    conn: &Connection,
    key_store: &MasterKeyStore,
    actor: &str,
    credential_id: &str,
    adapter: Option<&dyn AgentProviderAdapter>,
) -> Result<AgentCredentialMetadata, AgentGatewayError> {
    let (_meta, plain) = load_decrypted_credential(conn, key_store, actor, credential_id)?;
    let key_str = std::str::from_utf8(plain.as_bytes()).map_err(|_| {
        AgentGatewayError::InvalidInput("decrypted credential is not valid UTF-8".into())
    })?;
    if let Some(adp) = adapter {
        adp.validate_key_live(key_str, 5_000)?;
    } else if key_str.trim().len() < 8 {
        return Err(AgentGatewayError::InvalidInput(
            "decrypted key failed sanity check".into(),
        ));
    }
    let now = Timestamp::now().to_string();
    conn.execute(
        "UPDATE agent_credentials SET validated_at = ?2, updated_at = ?2 WHERE credential_id = ?1",
        params![credential_id, now],
    )?;
    conn.query_row(
        "SELECT credential_id, owner_user_id, provider, label, masked_preview,
                key_sha256, key_reference, status, validated_at, rotated_from_id,
                revoked_at, expires_at, created_at, updated_at
         FROM agent_credentials WHERE credential_id = ?1",
        params![credential_id],
        row_to_cred,
    )
    .map_err(Into::into)
}

pub fn rotate_agent_credential(
    conn: &Connection,
    key_store: &MasterKeyStore,
    actor: &str,
    old_credential_id: &str,
    new_raw_secret: &str,
    expires_at: Option<&str>,
) -> Result<AgentCredentialMetadata, AgentGatewayError> {
    let old: AgentCredentialMetadata = conn
        .query_row(
            "SELECT credential_id, owner_user_id, provider, label, masked_preview,
                    key_sha256, key_reference, status, validated_at, rotated_from_id,
                    revoked_at, expires_at, created_at, updated_at
             FROM agent_credentials WHERE credential_id = ?1 AND owner_user_id = ?2",
            params![old_credential_id, actor],
            row_to_cred,
        )
        .optional()?
        .ok_or_else(|| {
            AgentGatewayError::AccessDenied(format!("credential `{old_credential_id}` not found"))
        })?;

    let new_meta = add_agent_credential(
        conn,
        key_store,
        actor,
        old.provider,
        &old.label,
        new_raw_secret,
        expires_at,
    )?;
    let now = Timestamp::now().to_string();
    conn.execute(
        "UPDATE agent_credentials SET rotated_from_id = ?2 WHERE credential_id = ?1",
        params![new_meta.credential_id, old_credential_id],
    )?;
    conn.execute(
        "UPDATE agent_credentials SET status = 'revoked', revoked_at = ?2, updated_at = ?2 WHERE credential_id = ?1",
        params![old_credential_id, now],
    )?;

    conn.query_row(
        "SELECT credential_id, owner_user_id, provider, label, masked_preview,
                key_sha256, key_reference, status, validated_at, rotated_from_id,
                revoked_at, expires_at, created_at, updated_at
         FROM agent_credentials WHERE credential_id = ?1",
        params![new_meta.credential_id],
        row_to_cred,
    )
    .map_err(Into::into)
}

pub fn revoke_agent_credential(
    conn: &Connection,
    actor: &str,
    credential_id: &str,
) -> Result<(), AgentGatewayError> {
    let now = Timestamp::now().to_string();
    let updated = conn.execute(
        "UPDATE agent_credentials SET status = 'revoked', revoked_at = ?3, updated_at = ?3
         WHERE credential_id = ?1 AND owner_user_id = ?2",
        params![credential_id, actor, now],
    )?;
    if updated == 0 {
        return Err(AgentGatewayError::AccessDenied(format!(
            "credential `{credential_id}` not found for actor"
        )));
    }
    Ok(())
}

pub struct SetAgentPreferenceInput<'a> {
    pub actor: &'a str,
    pub project_name_or_id: Option<&'a str>,
    pub provider: ProviderKind,
    pub model_id: &'a str,
    pub credential_id: Option<&'a str>,
    pub allowed_providers: Vec<String>,
    pub allowed_models: Vec<String>,
    pub max_output_tokens: u32,
}

pub fn set_agent_preference(
    conn: &Connection,
    input: &SetAgentPreferenceInput<'_>,
) -> Result<AgentPreferenceRecord, AgentGatewayError> {
    if input.model_id.trim().is_empty() {
        return Err(AgentGatewayError::InvalidInput(
            "model_id cannot be empty".into(),
        ));
    }
    if !input.allowed_providers.is_empty()
        && !input
            .allowed_providers
            .iter()
            .any(|p| p.eq_ignore_ascii_case(input.provider.as_str()))
    {
        return Err(AgentGatewayError::AccessDenied(format!(
            "provider `{}` violates preference allowed_providers policy",
            input.provider.as_str()
        )));
    }
    if !input.allowed_models.is_empty() && !input.allowed_models.iter().any(|m| m == input.model_id)
    {
        return Err(AgentGatewayError::AccessDenied(format!(
            "model `{}` violates preference allowed_models policy",
            input.model_id
        )));
    }
    let proj_id = match input.project_name_or_id {
        Some(target) => Some(resolve_proj(conn, input.actor, Some(target))?.project_id),
        None => None,
    };
    let scope_key = match &proj_id {
        Some(pid) => format!("proj:{}:{pid}", input.actor),
        None => format!("user:{}", input.actor),
    };
    let now = Timestamp::now().to_string();
    let ap_json = serde_json::to_string(&input.allowed_providers)?;
    let am_json = serde_json::to_string(&input.allowed_models)?;

    conn.execute(
        "INSERT INTO agent_preferences (
            scope_key, owner_user_id, project_id, provider, model_id, credential_id,
            allowed_providers_json, allowed_models_json, max_output_tokens, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(scope_key) DO UPDATE SET
            provider = excluded.provider,
            model_id = excluded.model_id,
            credential_id = excluded.credential_id,
            allowed_providers_json = excluded.allowed_providers_json,
            allowed_models_json = excluded.allowed_models_json,
            max_output_tokens = excluded.max_output_tokens,
            updated_at = excluded.updated_at",
        params![
            scope_key,
            input.actor,
            proj_id,
            input.provider.as_str(),
            input.model_id,
            input.credential_id,
            ap_json,
            am_json,
            i64::from(input.max_output_tokens.clamp(64, 32_768)),
            now,
        ],
    )?;

    Ok(AgentPreferenceRecord {
        scope_key,
        owner_user_id: input.actor.to_string(),
        project_id: proj_id,
        provider: input.provider,
        model_id: input.model_id.to_string(),
        credential_id: input.credential_id.map(ToString::to_string),
        allowed_providers: input.allowed_providers.clone(),
        allowed_models: input.allowed_models.clone(),
        max_output_tokens: input.max_output_tokens.clamp(64, 32_768),
        updated_at: now,
    })
}

pub fn get_effective_agent_preference(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
) -> Result<Option<AgentPreferenceRecord>, AgentGatewayError> {
    let mut keys = Vec::new();
    if let Some(target) = project_name_or_id {
        let proj = resolve_proj(conn, actor, Some(target))?;
        keys.push(format!("proj:{actor}:{}", proj.project_id));
    }
    keys.push(format!("user:{actor}"));

    for k in keys {
        let row = conn
            .query_row(
                "SELECT scope_key, owner_user_id, project_id, provider, model_id, credential_id,
                        allowed_providers_json, allowed_models_json, max_output_tokens, updated_at
                 FROM agent_preferences WHERE scope_key = ?1",
                params![k],
                |r| {
                    let p_s: String = r.get(3)?;
                    let ap_s: String = r.get(6)?;
                    let am_s: String = r.get(7)?;
                    let tok: i64 = r.get(8)?;
                    Ok(AgentPreferenceRecord {
                        scope_key: r.get(0)?,
                        owner_user_id: r.get(1)?,
                        project_id: r.get(2)?,
                        provider: ProviderKind::parse(&p_s).unwrap_or(ProviderKind::OpenAi),
                        model_id: r.get(4)?,
                        credential_id: r.get(5)?,
                        allowed_providers: serde_json::from_str(&ap_s).unwrap_or_default(),
                        allowed_models: serde_json::from_str(&am_s).unwrap_or_default(),
                        max_output_tokens: u32::try_from(tok.max(64)).unwrap_or(2048),
                        updated_at: r.get(9)?,
                    })
                },
            )
            .optional()?;
        if let Some(pref) = row {
            return Ok(Some(pref));
        }
    }
    Ok(None)
}

pub fn create_agent_session(
    conn: &Connection,
    key_store: &MasterKeyStore,
    actor: &str,
    project_name_or_id: Option<&str>,
    provider: ProviderKind,
    model_id: &str,
    credential_id: &str,
) -> Result<AgentSessionRecord, AgentGatewayError> {
    let proj = resolve_proj(conn, actor, project_name_or_id)?;
    let (cred_meta, _plain) = load_decrypted_credential(conn, key_store, actor, credential_id)?;
    if cred_meta.provider != provider {
        return Err(AgentGatewayError::InvalidInput(format!(
            "credential provider `{}` does not match session provider `{}`",
            cred_meta.provider.as_str(),
            provider.as_str()
        )));
    }
    if let Some(pref) = get_effective_agent_preference(conn, actor, Some(&proj.project_id))? {
        if !pref.allowed_providers.is_empty()
            && !pref
                .allowed_providers
                .iter()
                .any(|p| p.eq_ignore_ascii_case(provider.as_str()))
        {
            return Err(AgentGatewayError::AccessDenied(format!(
                "provider `{}` blocked by project/user policy",
                provider.as_str()
            )));
        }
        if !pref.allowed_models.is_empty() && !pref.allowed_models.iter().any(|m| m == model_id) {
            return Err(AgentGatewayError::AccessDenied(format!(
                "model `{model_id}` blocked by project/user policy"
            )));
        }
    }
    let session_id = format!("ags_{}", Uuid::new_v4().simple());
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO agent_sessions (
            session_id, owner_user_id, project_id, provider, model_id,
            credential_id, status, cancelled, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'active', 0, ?7, ?7)",
        params![
            session_id,
            actor,
            proj.project_id,
            provider.as_str(),
            model_id,
            credential_id,
            now,
        ],
    )?;
    Ok(AgentSessionRecord {
        session_id,
        owner_user_id: actor.to_string(),
        project_id: proj.project_id,
        provider,
        model_id: model_id.to_string(),
        credential_id: credential_id.to_string(),
        status: "active".into(),
        cancelled: false,
        created_at: now.clone(),
        updated_at: now,
    })
}

pub fn cancel_agent_session(
    conn: &Connection,
    actor: &str,
    session_id: &str,
) -> Result<(), AgentGatewayError> {
    let now = Timestamp::now().to_string();
    let updated = conn.execute(
        "UPDATE agent_sessions SET status = 'cancelled', cancelled = 1, updated_at = ?3
         WHERE session_id = ?1 AND owner_user_id = ?2",
        params![session_id, actor, now],
    )?;
    if updated == 0 {
        return Err(AgentGatewayError::AccessDenied(format!(
            "agent session `{session_id}` not found for actor"
        )));
    }
    Ok(())
}

pub struct InvokeAgentSessionInput<'a> {
    pub actor: &'a str,
    pub session_id: &'a str,
    pub prompt: &'a str,
    pub max_context_nodes: usize,
    pub timeout_ms: u64,
    pub max_retries: usize,
    pub auth_verified: bool,
}

#[allow(clippy::too_many_arguments)]
fn record_provenance(
    conn: &Connection,
    session: &AgentSessionRecord,
    prompt_sha256: &str,
    context_node_ids: &[String],
    tool_outcomes: &[AgentToolOutcome],
    usage: &TokenCostUsage,
    status: &str,
    error_detail: Option<&str>,
) -> Result<i64, AgentGatewayError> {
    let now = Timestamp::now().to_string();
    let ctx_json = serde_json::to_string(context_node_ids)?;
    let tool_json = serde_json::to_string(tool_outcomes)?;
    conn.execute(
        "INSERT INTO agent_provenance_log (
            session_id, project_id, owner_user_id, provider, model_id, prompt_sha256,
            context_node_ids_json, tool_calls_json, input_tokens, output_tokens,
            estimated_cost_usd, status, error_detail, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            session.session_id,
            session.project_id,
            session.owner_user_id,
            session.provider.as_str(),
            session.model_id,
            prompt_sha256,
            ctx_json,
            tool_json,
            i64::try_from(usage.input_tokens).unwrap_or(i64::MAX),
            i64::try_from(usage.output_tokens).unwrap_or(i64::MAX),
            usage.estimated_cost_usd,
            status,
            error_detail.map(redact_secrets),
            now,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn invoke_agent_session(
    conn: &Connection,
    key_store: &MasterKeyStore,
    adapter: &dyn AgentProviderAdapter,
    input: &InvokeAgentSessionInput<'_>,
    cancel: &CancellationHandle,
) -> Result<AgentInvocationResult, AgentGatewayError> {
    let session: AgentSessionRecord = conn
        .query_row(
            "SELECT session_id, owner_user_id, project_id, provider, model_id,
                    credential_id, status, cancelled, created_at, updated_at
             FROM agent_sessions WHERE session_id = ?1 AND owner_user_id = ?2",
            params![input.session_id, input.actor],
            |r| {
                let p_s: String = r.get(3)?;
                let c_flag: i64 = r.get(7)?;
                Ok(AgentSessionRecord {
                    session_id: r.get(0)?,
                    owner_user_id: r.get(1)?,
                    project_id: r.get(2)?,
                    provider: ProviderKind::parse(&p_s).unwrap_or(ProviderKind::OpenAi),
                    model_id: r.get(4)?,
                    credential_id: r.get(5)?,
                    status: r.get(6)?,
                    cancelled: c_flag != 0,
                    created_at: r.get(8)?,
                    updated_at: r.get(9)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| {
            AgentGatewayError::AccessDenied(format!(
                "agent session `{}` not found for actor",
                input.session_id
            ))
        })?;

    if session.cancelled || cancel.is_cancelled() {
        return Err(AgentGatewayError::Cancelled);
    }
    if adapter.provider_kind() != session.provider {
        return Err(AgentGatewayError::InvalidInput(
            "adapter provider does not match session provider".into(),
        ));
    }

    let (_cred_meta, plain_key) =
        load_decrypted_credential(conn, key_store, input.actor, &session.credential_id)?;
    let key_str = std::str::from_utf8(plain_key.as_bytes()).map_err(|_| {
        AgentGatewayError::InvalidInput("decrypted credential is not valid UTF-8".into())
    })?;

    // Assemble context strictly via M2 ACL-aware API scoped to `session.project_id`
    let gstore = SqliteGraphContextStore::new(conn);
    let nodes = gstore
        .query_nodes(
            input.actor,
            Some(&session.project_id),
            None,
            None,
            false,
            input.max_context_nodes.clamp(1, 64),
        )
        .map_err(|e| AgentGatewayError::AccessDenied(e.to_string()))?;
    let context_snippets: Vec<AgentContextSnippet> = nodes
        .iter()
        .map(|n| AgentContextSnippet {
            node_id: n.node_id.clone(),
            entity_kind: n.entity_kind.as_str().into(),
            label: n.label.clone(),
            fact_kind: n.fact_kind.as_str().into(),
            provenance_source: n.provenance_source.clone(),
        })
        .collect();
    let context_node_ids: Vec<String> = nodes.iter().map(|n| n.node_id.clone()).collect();

    let prompt_sha256 = hpc_contracts::encode_lower_hex(&Sha256::digest(input.prompt.as_bytes()));
    let ctx_req = AgentContextRequest {
        project_id: session.project_id.clone(),
        prompt: input.prompt.to_string(),
        model_id: session.model_id.clone(),
        max_output_tokens: 2048,
        timeout_ms: input.timeout_ms.clamp(200, 60_000),
        context_snippets,
    };

    // Bounded retries only for retryable transient failures
    let max_attempts = input.max_retries.clamp(1, 4);
    let mut last_err: Option<AgentGatewayError> = None;
    let mut output_opt: Option<AgentAdapterOutput> = None;
    for attempt in 0..max_attempts {
        if cancel.is_cancelled() {
            last_err = Some(AgentGatewayError::Cancelled);
            break;
        }
        match adapter.invoke(key_str, &ctx_req, cancel) {
            Ok(out) => {
                output_opt = Some(out);
                break;
            }
            Err(AgentGatewayError::ProviderFailure {
                provider,
                kind,
                message,
                retryable,
            }) => {
                let retry = retryable && attempt + 1 < max_attempts;
                last_err = Some(AgentGatewayError::ProviderFailure {
                    provider,
                    kind,
                    message,
                    retryable,
                });
                if !retry {
                    break;
                }
            }
            Err(e) => {
                last_err = Some(e);
                break;
            }
        }
    }

    let output = match output_opt {
        Some(out) => out,
        None => {
            let err = last_err.unwrap_or(AgentGatewayError::Cancelled);
            let _ = record_provenance(
                conn,
                &session,
                &prompt_sha256,
                &context_node_ids,
                &[],
                &TokenCostUsage::default(),
                "error",
                Some(&err.to_string()),
            );
            return Err(err);
        }
    };

    // Enforce declared allowlist + M1 Mutation Policy authorization on every tool call
    let declared = declared_tool_capabilities();
    let mut outcomes = Vec::with_capacity(output.tool_calls.len());
    for call in &output.tool_calls {
        let lower_op = call.tool_or_op.to_ascii_lowercase();
        let lower_cap = call.capability.to_ascii_lowercase();
        if FORBIDDEN_AGENT_TOOLS
            .iter()
            .any(|f| lower_op.contains(f) || lower_cap.contains(f))
        {
            outcomes.push(AgentToolOutcome {
                tool_or_op: call.tool_or_op.clone(),
                capability: call.capability.clone(),
                allowed: false,
                reason: "forbidden raw shell or privileged capability".into(),
            });
            continue;
        }
        let spec_opt = declared
            .iter()
            .find(|d| d.tool_or_op == call.tool_or_op && d.capability == call.capability);
        let Some(_spec) = spec_opt else {
            outcomes.push(AgentToolOutcome {
                tool_or_op: call.tool_or_op.clone(),
                capability: call.capability.clone(),
                allowed: false,
                reason: "tool/capability not in declared agent allowlist".into(),
            });
            continue;
        };
        let eval_res = evaluate_and_record_mutation(
            conn,
            &EvaluateMutationInput {
                actor: input.actor,
                auth_verified: input.auth_verified,
                project_name_or_id: Some(&session.project_id),
                action: &call.tool_or_op,
                capability: &call.capability,
                risk_level: call.risk_level,
                target: &call.target,
                approval_id: call.approval_id.as_deref(),
                idempotency_key: call.idempotency_key.as_deref(),
                detail_for_audit: &format!("agent session {}", session.session_id),
            },
        );
        match eval_res {
            Ok(dec) => outcomes.push(AgentToolOutcome {
                tool_or_op: call.tool_or_op.clone(),
                capability: call.capability.clone(),
                allowed: dec.allowed,
                reason: dec.decision,
            }),
            Err(e) => outcomes.push(AgentToolOutcome {
                tool_or_op: call.tool_or_op.clone(),
                capability: call.capability.clone(),
                allowed: false,
                reason: e.to_string(),
            }),
        }
    }

    let prov_id = record_provenance(
        conn,
        &session,
        &prompt_sha256,
        &context_node_ids,
        &outcomes,
        &output.usage,
        "ok",
        None,
    )?;

    // Record Decision node in M2 graph without prompt text or API credentials
    let dec_key = format!("agent-dec-{prov_id}");
    let _ = gstore.upsert_node(
        input.actor,
        &session.project_id,
        &UpsertGraphNodeInput {
            entity_kind: GraphEntityKind::Decision,
            external_key: &dec_key,
            label: &format!("{} ({})", session.model_id, output.provider_request_id),
            fact_kind: FactKind::Observed,
            provenance_source: "agent_gateway",
            provenance_record_id: &prov_id.to_string(),
            confidence: 1.0,
            properties: serde_json::json!({
                "provider": session.provider.as_str(),
                "prompt_sha256": prompt_sha256,
                "context_nodes": context_node_ids.len(),
                "tool_calls": outcomes.len(),
            }),
            expires_at: None,
        },
    );

    Ok(AgentInvocationResult {
        session_id: session.session_id,
        project_id: session.project_id,
        provider: session.provider,
        model_id: session.model_id,
        message_text: redact_secrets(&output.message_text),
        context_node_ids,
        tool_outcomes: outcomes,
        usage: output.usage,
        provenance_event_id: prov_id,
    })
}

pub fn list_agent_provenance(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
    limit: usize,
) -> Result<Vec<AgentProvenanceEntry>, AgentGatewayError> {
    let proj = resolve_proj(conn, actor, project_name_or_id)?;
    let cap = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
    let mut stmt = conn.prepare(
        "SELECT event_id, session_id, project_id, owner_user_id, provider, model_id,
                prompt_sha256, context_node_ids_json, tool_calls_json, input_tokens,
                output_tokens, estimated_cost_usd, status, error_detail, created_at
         FROM agent_provenance_log
         WHERE project_id = ?1
         ORDER BY event_id DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![proj.project_id, cap], |r| {
            let p_s: String = r.get(4)?;
            let ctx_s: String = r.get(7)?;
            let tc_s: String = r.get(8)?;
            let in_t: i64 = r.get(9)?;
            let out_t: i64 = r.get(10)?;
            Ok(AgentProvenanceEntry {
                event_id: r.get(0)?,
                session_id: r.get(1)?,
                project_id: r.get(2)?,
                owner_user_id: r.get(3)?,
                provider: ProviderKind::parse(&p_s).unwrap_or(ProviderKind::OpenAi),
                model_id: r.get(5)?,
                prompt_sha256: r.get(6)?,
                context_node_ids: serde_json::from_str(&ctx_s).unwrap_or_default(),
                tool_calls: serde_json::from_str(&tc_s).unwrap_or_default(),
                input_tokens: in_t.max(0) as u64,
                output_tokens: out_t.max(0) as u64,
                estimated_cost_usd: r.get(11)?,
                status: r.get(12)?,
                error_detail: r.get(13)?,
                created_at: r.get(14)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
