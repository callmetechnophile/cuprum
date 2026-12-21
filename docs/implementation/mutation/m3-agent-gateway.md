# M3 — Provider-neutral agent gateway

## Objective
Allow users to connect supported AI providers with their own credentials while keeping provider-specific APIs behind a stable Cuprum agent interface.

## Required behavior
- Define provider adapter, model capability, session, context request, tool call, response, token/cost metadata and cancellation contracts.
- User-supplied API keys are encrypted at rest using OS-backed or dedicated secret storage; never log, graph-store or return plaintext keys.
- Provide add, validate, select, rotate and revoke credential flows. Mask credentials in CLI output.
- Support per-user and per-project provider/model selection and policy restrictions.
- Context is assembled through M2 ACL-aware APIs and filtered by current user/project permissions.
- Agent tools are typed, allowlisted and policy-checked through M1. No arbitrary shell/root access.
- Record prompt/context references and action provenance without retaining sensitive content unnecessarily.
- Handle rate limits, timeouts, provider failures, cancellation and bounded retries.
- Do not assume one provider's tool-call semantics or context window apply to all providers.

## Acceptance criteria
- Provider-neutral trait/interface and at least one provider adapter.
- Secret storage, rotation, revocation and redaction tests.
- Context isolation and tool authorization tests.
- Mock provider tests for timeout, rate limit, malformed output and cancellation.
- Document provider data handling and user responsibility for external API billing.

## Dependencies
M0 project identity, M1 policy engine, M2 graph context engine.
