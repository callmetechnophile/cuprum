# Product Context: Cuprum

**Cuprum** is a modular electronics engineering workstation and compute orchestration platform for native Linux and Windows 11 + WSL2 (Tier 1 Debian 13 and Tier 2 capability-compatible Linux distributions).

## Vision & Goals

- Provide a unified, reproducible interface for discovering, installing, managing, and executing electronics engineering software across 11 engineering categories (TCAD, IC Design, FPGA/RTL, PCB/CAD, Embedded/Firmware, Programming/Build, Instrumentation, RF/DSP, AI/ML, Infrastructure/DevOps, and Technical Documentation/Data).
- Enforce a Rust-authoritative core engine (`cuprum-core` and 14 specialized workspace crates) communicating over a versioned Unix Domain Socket (`/run/cuprum/cuprum.sock`) with a Python API and CLI layer.
- Separate containerized category toolchains (Podman + Buildah, stored on `D:\Electronics` with a strict 50 GB logical cache/staging budget) from cloud-synced manifests/configurations (Google Drive API) and optional remote compute (Google Colab CPU/GPU/TPU and explicitly partitioned staged hybrid workflows).
- Calculate transparent, evidence-based simulation computational footprints before execution and require explicit user confirmation before launching or routing any workload.

## Core Principles

1. **Verifiable Registry Integrity**: Never invent repository URLs, versions, sizes, or compatibility claims; use `null` and explicit verification statuses where unverified.
2. **Rust-Authoritative Execution**: Python API and CLI must never bypass the Rust core for tool execution, policy checks, or storage budgeting.
3. **Explicit User Confirmation**: Never silently start or reroute workloads between local WSL2/Podman and Google Colab.
4. **Drive Discipline**: Installation root at `D:\Electronics`, caches/packages strictly inside `D:\Packages`, never auto-delete user projects or simulation outputs.
