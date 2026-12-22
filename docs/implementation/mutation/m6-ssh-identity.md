# M6 — SSH identity, user mapping and remote sessions

## Objective
Provide secure SSH-based remote access and project-scoped working sessions with auditable user identity.

## CLI direction
- `cuprum --ssh <host-or-profile>`: manage an SSH connection using a named host/profile and validated options.
- `cuprum --project o <project-name> --ssh <host-or-profile>`: open a project working session on a remote host.
- Optional `--user <cuprum-username>` selects an authorized Cuprum identity; it must not be treated as a password or authentication key.

## Identity model
- Authenticate the person through a trusted local/enterprise identity mechanism.
- Assign immutable Cuprum user ID and unique username.
- Map Cuprum identity to an authorized OS/cluster account.
- Use existing SSH keys held by an agent, short-lived SSH certificates or approved delegated credentials.
- Never derive a secret from a username and never share one cluster credential across users.
- Enforce project membership, host allowlists, command/tool permissions and quotas.

## Remote session behavior
- Verify host key and trust policy; no silent host-key acceptance.
- Support session creation, status, attach, detach and termination.
- Bind session to user, project, host, working directory, credential identity and audit correlation ID.
- Limit agent and tool access to declared capabilities.
- Preserve local Unix socket IPC; remote traffic uses a separately versioned authenticated protocol.

## Acceptance criteria
- Tests for host-key mismatch, expired/revoked identity, unauthorized user mapping, session expiry and cleanup.
- Audit records identify immutable user ID and project.
- No arbitrary root execution or password/secret logging.
- Clear distinction between SSH connectivity and OpenPBS resource allocation.

## Dependencies
M0 project identity, M1 policy engine, M2 context/provenance; M5 account manager optional for identity-provider integration.
