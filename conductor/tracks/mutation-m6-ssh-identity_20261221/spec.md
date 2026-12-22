# Spec: PR #28 (M6) — SSH Identity, User Mapping, and Remote Sessions

## Source Contract
- `docs/implementation/mutation/m6-ssh-identity.md`
- Dependencies: M0 (`projects`), M1 (`mutation_policy`), M2 (`graph_context` provenance/context), optional M5 (`account_integrations`). Local Unix Domain Socket IPC stays strictly local; remote SSH traffic uses a separately versioned authenticated session/transport model.

## Requirements
1. **Immutable Identity & User Mapping (`cuprum-core::ssh_identity`)**
   - Assign immutable `cuprum_user_id` (`cuid_<uuid>`) paired with unique `cuprum_username`.
   - Map `cuprum_user_id` -> authorized OS/cluster account (`remote_os_user`) per target host/profile with explicit `host_allowlist` and `credential_mode` (`ssh_agent | short_lived_cert | delegated_credential`).
   - Never treat `--user <cuprum-username>` as a password or credential, never derive secrets from usernames, never share cluster credentials across distinct users, and reject arbitrary root mappings (`remote_os_user == "root"` rejected fail closed unless explicitly audited/denied).
   - Enforce expiry/revocation on identities and certificates (`expires_at`, `revoked_at`).
2. **Host-Key Verification & Safe SSH Profile Validation**
   - Register SSH host profiles (`profile_name`, `hostname`, `port`, pinned `host_key_fingerprint`, strict `HostKeyTrustPolicy::StrictPinned`).
   - Never silently accept mismatched or unknown host keys (`HostKeyMismatch` fails closed immediately and logs an audit event).
   - Validate all SSH flags/options against injection (reject `-oProxyCommand=...`, shell metacharacters, empty hosts, or non-allowlisted hosts).
3. **Remote Working Session Lifecycle & Capabilities**
   - Support session `create`, `status`, `attach`, `detach`, and `terminate`, plus `cleanup_expired_sessions`.
   - Bind every session to immutable `cuprum_user_id`, `cuprum_username`, optional/required `project_id`, host profile, `remote_workdir`, `credential_id`, `audit_correlation_id`, and `ssh_protocol_version` (distinct from local UDS IPC!).
   - Limit remote agent/tool operations strictly to declared allowlisted capabilities via M1 policy & project membership; append audit events (`ssh_audit_events`) identifying immutable `cuprum_user_id` and `project_id` with zero secret/private-key leakage.
   - Distinguish SSH connectivity from OpenPBS resource allocation cleanly (`connectivity_mode: "ssh_interactive_session"`, never conflated with `pbs_batch_allocation`).
4. **CLI & IPC Contract**
   - `cuprum --ssh <host-or-profile> [--user <cuprum-username>] [status|attach|detach|terminate|profiles|identities|audit]`
   - `cuprum --project o <project-name> --ssh <host-or-profile> [--user <cuprum-username>]` — opens a project-bound remote working session seamlessly alongside existing `--project o <name>` flows!
5. **Tests & Documentation**
   - `m6_ssh_identity_tests.rs`: host-key mismatch rejection, expired/revoked identity & cert, unauthorized user mapping, root execution denial, cross-user credential separation, session expiry & cleanup, M1/M2 audit provenance with immutable user ID & project, and option-injection defense.
   - `tests/test_mutation_m6_ssh.py` & `docs/architecture/ssh-identity-sessions.md`.
