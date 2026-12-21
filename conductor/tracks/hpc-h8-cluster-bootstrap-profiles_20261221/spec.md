# Spec: PR #20 (H8) — New-Cluster Bootstrap and Deployment Profiles

**Track:** `hpc-h8-cluster-bootstrap-profiles_20261221`  
**PR / Branch:** `#20` / `hpc/h8-cluster-bootstrap-profiles-v2` (rebased onto `main`)  
**Request Doc:** `docs/implementation/hpc/h8-cluster-bootstrap-profiles-v2.md`  
**Architecture Baseline:** `docs/architecture/hpc-control-plane.md` (§10, §14)

## Goal
Implement deployment profiles (`workstation`, `hpc_client`, `hpc_controller`, `compute_node_agent`) and a staged, administrator-approved OpenPBS + rootless Podman cluster bootstrapper for prepared Linux hosts.

## Acceptance Criteria
1. **Deployment Profiles & Backward Compatibility:** `Workstation`, `HpcClient`, `HpcController`, and `ComputeNodeAgent` profiles define isolated systemd units, runtime directories, and data-preserving uninstall semantics (`distribution/linux/install.sh --profile ...`, `uninstall.sh --profile ...`, and `cuprum hpc bootstrap`), preserving existing workstation installs completely.
2. **Staged Bootstrap Workflow:** Enforces `preflight` → `plan` (with unified config diff and preserved administrator-owned paths) → explicit administrator approval → transactional staged `apply` (with pre-change backup snapshots) → health/smoke qualification → `upgrade` → `rollback` → data-preserving `uninstall`.
3. **Disposable Multi-Node Qualification & Admin Data Preservation:** Multi-node (`control` + `exec-01` + `exec-02`) tests exercise OpenPBS + rootless Podman qualification, upgrade, rollback to exact pre-upgrade snapshots, and data-preserving uninstall while proving administrator-owned settings (`/etc/cuprum/admin-policy.conf`, projects, and site configs) are untouched.
4. **Hard Scope Exclusions:** Explicitly rejects bare-metal PXE imaging, firmware/BMC management, network switch configuration, IPAM, rack power control, and distributed filesystem deployment, plus rejects rootful Podman or privileged container fallbacks.
