# Specification: Cuprum Full System Remediation & Integration

**Track ID:** system-remediation_20261213
**Branch:** `fix/system-integration`
**Created:** 2026-12-13
**Status:** In Progress

## Component Dependency Map

```text
launcher/cuprum.ps1 + installer/*.ps1
  └─> host diagnostics & workspace discovery (CUPRUM_HOME / Git root)
        └─> WSL2 Debian 13 + systemd + Podman + Buildah + cuprumd
              └─> Rust Core (ipc-server: UDS / Windows Named Pipe)
                    ├─> cuprum-core -> registry-engine (SQLite), resolver-engine, storage-manager (50 GB 8-bucket)
                    ├─> environment-engine (real disk discovery) + container-manager (Command Podman/Buildah)
                    ├─> workload-analyzer (canonical profiles) + execution-policy + scheduler-engine (SQLite 12-state)
                    └─> Python API (CuprumClient -> Rust IPC -> DriveAdapter / GoogleColabCliAdapter)
```

## Remediation Checklist (Phases A–L)

- [ ] Phase A: Workspace discovery (`CUPRUM_HOME`) & Windows host diagnostics
- [ ] Phase B: Version-aware `GoogleColabCliAdapter` aligned with official `google-colab-cli`
- [ ] Phase C: Drive v3 file-ID update fix, folder-scoped paginated queries, OAuth2 PKCE + loopback + refresh + Windows DPAPI
- [ ] Phase D: Bidirectional Drive sync with SQLite identity/conflict store
- [ ] Phase E: Rust real `Command` execution runner for Podman/Buildah + persistent 12-state SQLite job lifecycle
- [ ] Phase F: Complete 21-operation RPC surface, NDJSON progress streaming, Windows Named Pipe + Linux UDS transport
- [ ] Phase G: Canonical workload profile schema (Rust/Python parity) + Rust-authoritative Drive/Colab routing
- [ ] Phase H: Real filesystem disk space probing + 8-bucket 50 GB budget enforcement
- [ ] Phase I: `registry/reports/verification-report.json` + `programming_build` & `infrastructure_devops` Containerfiles + 20-tool audit
- [ ] Phase J: Full Debian 13 WSL2 provisioning scripts + dynamic `launcher/cuprum.ps1`
- [ ] Phase K: Integration, golden-vector, and live/blocked external test suite
- [ ] Phase L: `docs/reports/remediation-report.md` & `docs/reports/remediation-report.json`
