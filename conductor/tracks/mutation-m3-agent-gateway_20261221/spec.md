# Spec: PR #25 (M3) — Provider-Neutral Agent Gateway & Context Interface

## Source Contract
- `docs/implementation/mutation/m3-agent-gateway.md`
- Dependencies: M0 (`projects.rs`), M1 (`mutation_policy.rs`), M2 (`graph_context.rs`), plus `security-manager` AES-256-GCM (`MasterKeyStore` + `encrypt_secret_with_key` / `decrypt_secret_with_key`).

## Requirements
1. **Provider-Neutral Gateway Contracts (`cuprum-core::agent_gateway`)**
   - Define vendor-neutral traits & data contracts:
     - `ProviderId` (`OpenAi`, `Anthropic`, `Gemini`, `LocalOllama`, etc.), `ModelCapability`, `AgentSession`, `AgentContextRequest`, `TypedToolCall`, `AgentGatewayResponse`, `TokenCostUsage`, `AgentCancellationHandle`, and `AgentProviderAdapter` trait (`invoke(...)`, `validate_credentials(...)`, `capabilities(...)`).
     - At least two adapters: `OpenAiCompatibleHttpAdapter` (live HTTPS via `ureq` with configurable base URL / timeouts / bounded retries on 429 & 5xx / cancellation checks) + deterministic `MockProviderAdapter` / test harness adapter supporting timeout, rate-limit (`429`), malformed JSON/tool output, provider error, and cancellation simulation.
2. **Encrypted Credential Lifecycle (Zero Plaintext Exposure)**
   - Encrypt user-supplied provider API keys at rest via `security_manager::{MasterKeyStore, encrypt_secret_with_key, decrypt_secret_with_key}` with context-bound AAD (`agent_gateway:{user_id}:{provider}`).
   - Store only ciphertext metadata + masked preview (`sk-...abcd`), fingerprint, `key_version`, `revoked_at`, and `expires_at` in SQLite schema v16 (`agent_credentials`, `agent_preferences`, `agent_sessions`, `agent_provenance_log`).
   - Implement `add`, `validate`, `select` (per-user & per-project provider/model + policy restrictions), `rotate`, and `revoke` credential flows; never log, graph-store, or return plaintext keys.
3. **M2 Context Assembly, M1 Tool Authorization & Provenance**
   - Assemble context strictly via M2 ACL-filtered `SqliteGraphContextStore` for the authorized caller + project (Project A context never leaks into Project B sessions).
   - Every typed agent tool call is allowlisted against declared capabilities (`declared_tool_capabilities`), forbids `raw_shell`/`sudo_exec`/arbitrary root, and is evaluated/audited through M1 `evaluate_and_record_mutation`.
   - Record prompt/context references, token/cost metadata, and decision provenance into `agent_provenance_log` & M2 graph (`Agent`, `Decision`, `Event` nodes) using scrubbed digests/references without storing plaintext secrets or raw sensitive prompt bodies unnecessarily.
4. **Documentation & Verification**
   - Document provider data handling, privacy boundaries, secret storage, and explicit user responsibility for external API billing in `docs/architecture/agent-gateway.md`.
   - Add unit + adversarial integration tests (`m3_agent_gateway_tests.rs`) and UDS E2E tests (`tests/test_mutation_m3_agents.py`).
