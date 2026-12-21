# Cuprum M1 — Mutation Mode Policy & Authorization Threat Model

## 1. Execution Modes

| Mode | Behavior |
|---|---|
| `Normal` | Read-only default. Mutating project/remote/cluster/credential actions fail closed (`MUTATION_POLICY_DENIED`). |
| `Mutation` | Policy-authorized write mode scoped strictly to one active project (`active_project_id`), explicit capability grants, risk ceiling, quota, policy version, and single-use high-impact approvals. |
| `Restricted` | Emergency hard read-only lock blocking all mutations across all projects until explicitly lifted back to `Normal` and re-activated. |

## 2. Risk Levels & Declared Tool Capabilities

| Tool / Operation | Capability | Risk Level | Strong Approval | Mutating |
|---|---|---|---|---|
| `project.inspect` | `project:read` | `read_only` | No | No |
| `project.write_file` | `project:write` | `standard_write` | No | Yes |
| `project.associate_tool` | `project:tool_bind` | `standard_write` | No | Yes |
| `remote.github_publish` | `remote:publish` | `high_impact` | Yes | Yes |
| `account.credential_modify` | `account:credential_write` | `high_impact` | Yes | Yes |
| `cluster.job_submit` | `cluster:submit` | `high_impact` | Yes | Yes |
| `project.destructive_purge` | `project:destructive` | `high_impact` | Yes | Yes |

Forbidden untrusted capabilities (`raw_shell`, `shell_exec`, `arbitrary_root`, `sudo_exec`, `bypass_policy`) are unconditionally rejected at grant creation and evaluation time.

## 3. Fail-Closed Guarantees

1. **Authenticated Activation:** `activate_mutation_mode` requires explicit `--approve` (`auth_verified = true`) and non-viewer project ownership/editor membership.
2. **Project Isolation:** Grants are bound to a single `project_id` and `policy_version`. Actions targeting a different project fail closed even while Mutation Mode is active.
3. **Least-Privilege Quotas & Revocation:** Each grant carries `max_risk`, `quota_remaining`, optional `expires_at`, and can be revoked immediately or globally invalidated by `bump_project_policy_version`.
4. **High-Impact Single-Use Approvals:** Destructive/remote/credential/cluster actions require an unconsumed entry in `mutation_approvals` matching `principal_id`, `project_id`, `capability`, and exact `target_resource` (wildcards `*` are rejected).
5. **Append-Only Secret-Redacted Audit (`mutation_audit_events`):** SQLite triggers abort any `UPDATE` or `DELETE` against `mutation_audit_events`, and all free-text fields pass through `scrub_audit_field` (`redact_secrets` + PEM block redaction) prior to insert.
6. **IPC Enforcement:** `ipc-server` exposes `mutation_mode_status`, `mutation_mode_activate`, `mutation_mode_deactivate`, `mutation_mode_restrict`, `mutation_grant_set`, `mutation_grant_revoke`, `mutation_grant_list`, `mutation_approval_grant`, `mutation_evaluate_action`, `mutation_audit_list`, and `mutation_declared_capabilities` backed by `CuprumEngine`.
