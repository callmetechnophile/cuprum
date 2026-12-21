# Cuprum M3 — Provider-Neutral Agent Gateway Architecture & Data Handling

## 1. Provider-Neutral Interface

All agent traffic runs behind `AgentProviderAdapter` ([agent_gateway.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/agent_gateway.rs)), decoupling Cuprum sessions, credentials, ACL context assembly, and tool authorization from OpenAI, Anthropic, Gemini, or local Ollama HTTP schemas.

## 2. Credential Security & Redaction

- User-supplied provider keys are encrypted at rest via `security_manager::MasterKeyStore` (`AES-256-GCM` with actor + provider context binding).
- SQLite `agent_credentials` (schema v16) stores ONLY masked previews (`sk-p...abcd`), SHA-256 digests, key references, and ciphertext envelopes.
- Plaintext keys are never written to logs, never stored in M2 `graph_nodes`, and never returned by IPC or CLI responses.
- Full add, validate, select, rotate (revoking prior credential), and revoke workflows are enforced in Rust.

## 3. ACL Context Assembly & M1 Tool Authorization

- Context payloads are assembled exclusively via M2 (`SqliteGraphContextStore::query_nodes`) scoped to `(actor, project_id)`. Project A sessions cannot retrieve Project B graph nodes.
- Requested tool calls are checked against `declared_tool_capabilities()` and explicitly block `raw_shell`, `shell_exec`, `bash`, `sudo_exec`, and `arbitrary_root`.
- Authorized allowlisted calls pass through M1 (`evaluate_and_record_mutation`), failing closed unless Mutation Mode, least-privilege grants, and high-impact single-use approvals are satisfied.

## 4. Data Handling & User Billing Responsibility

- Cuprum does **not** proxy, resell, or subsidize external LLM API tokens. Users connect their own API credentials and remain solely responsible for provider billing, usage quotas, rate limits, and third-party terms/data-retention policies configured on their account.
- Cuprum stores prompt SHA-256 hashes, context node ID references, token/cost counts, and scrubbed tool outcomes in `agent_provenance_log` rather than retaining unnecessary sensitive prompt bodies or credentials.
