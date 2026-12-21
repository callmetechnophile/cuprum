# Spec: PR #23 (M1) — Mutation Mode Policy and Authorization Engine

**Track:** `mutation-m1-policy-engine_20261221`  
**PR / Branch:** `#23` / `mutation/m1-policy-engine` (rebased onto `main`)  
**Request Doc:** `docs/implementation/mutation/m1-policy-engine.md`

## Goal
Implement a global Mutation Mode capability with per-project activation and least-privilege authorization enforced authoritatively at the Rust core / daemon boundary (`cuprum_state.sqlite` + `ipc-server`), never only in CLI presentation.

## Required Behavior
1. **Explicit Modes (`Normal`, `Mutation`, `Restricted`):**
   - `normal`: read-only by default (workstation & project mutations fail closed unless explicitly exempted local project metadata setup / user-interactive flows, or gated behind active Mutation Mode per policy).
   - `mutation`: policy-authorized writes scoped strictly to active project, granted capabilities, quotas, risk-level approval, and policy version.
   - `restricted`: fail-closed read-only lock blocking all mutations immediately regardless of existing grants.
2. **Principals, Roles, Capabilities, Risk Classification & Quotas:**
   - Model user (`principal_id`), `project_id`, `role` (`owner`/`maintainer`/`viewer`), `tool_id`/tool capability, `action_kind`, `risk_level` (`LowReadOnly`, `StandardProjectWrite`, `HighImpactDestructiveOrRemote`), quota limits, approval tokens (`approval_id`), policy version, and grant/grant-revocation state.
   - Every mutating tool/IPC operation declares its required capability and risk level. High-risk operations (`destructive`, `remote`, `credential`, `account`, `cluster`) require explicit stronger approval and refuse wildcards.
3. **Daemon Enforcement, Audit Log & Idempotency:**
   - Enforce policy at the `CuprumEngine` / `ipc-server` boundary (no alternate IPC or plugin bypass).
   - Append-only secret-redacted `mutation_audit_events` table recording `correlation_id`, `actor`, `project_id`, `requested_action`, `risk_level`, `policy_version`, `decision` (`allow`/`deny`), `approval_id`, `target`, `idempotency_key`, `outcome`, and `created_at` (never storing credentials or secrets).
   - Enforce `idempotency_key` deduplication for retried mutations and fail closed whenever identity, policy, approval, or audit persistence is unavailable.
4. **CLI Contract:**
   - `cuprum --mutation status [--project <name>]` — display current mode, effective actor permissions, active project scope, and policy version without exposing secrets.
   - `cuprum --mutation activate --project <name> [--reason ...] [--approve]` — activate Mutation Mode on an owned/authorized active project.
   - `cuprum --mutation deactivate [--project <name>]` / `--restrict` — return to `normal` (read-only) or enter `restricted` (fail-closed) mode.
   - Also preserve `cuprum policy ...` / grant/approve/revoke helpers cleanly without breaking existing commands.
