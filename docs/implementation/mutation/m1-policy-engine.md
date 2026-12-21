# M1 — Mutation Mode policy and authorization engine

## Objective
Introduce a global Mutation Mode capability with per-project activation and permissions. Normal mode remains read-only by default. Mutation Mode does not grant blanket authority.

## Required behavior
- Define modes: Normal (read-only), Mutation (policy-authorized writes), and Restricted (read-only fail-closed state).
- Require explicit activation and an active project for project-scoped mutations.
- Model user, project, role, tool, resource, action, scope, approval and policy.
- Enforce authorization at the daemon/tool boundary, not only in CLI presentation.
- Support least-privilege grants, project isolation, quotas, approval requirements, policy versioning and revocation.
- Classify actions by risk; destructive, remote, credential, account, and cluster mutations require stronger approval.
- Record append-only audit events with actor, project, requested action, policy decision, approval, target, result and correlation ID.
- Use idempotency keys for retried mutations and define failure/partial-completion behavior.
- Fail closed if identity, policy, audit persistence or approval state is unavailable.

## Security constraints
- No username-as-secret authentication.
- No unrestricted shell or arbitrary root access for agents.
- No policy bypass through alternate IPC or plugin paths.
- Secrets are never included in audit payloads.
- Local Unix-domain socket IPC remains local; do not turn it into a remote protocol.

## Acceptance criteria
- Threat model and permission matrix are documented.
- Tests prove deny-by-default, cross-project isolation, revocation, approval, idempotency, audit integrity and fail-closed behavior.
- CLI activation/deactivation and status expose effective permissions without exposing credentials.
- Every mutating tool declares its required capability and risk level.

## Dependencies
M0 project identity and authorization principals.
