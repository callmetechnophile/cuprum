# CUPRUM

### Reproducible Engineering Environment, HPC Execution & MCP Control Plane

[![Rust](https://img.shields.io/badge/core-Rust%2021--crate-orange)](core/rust/Cargo.toml)
[![Platform](https://img.shields.io/badge/platform-Linux%20%7C%20WSL2-blue)](#platform--runtime)
[![Runtime](https://img.shields.io/badge/runtime-Rootless%20Podman-2496ED)](https://podman.io/)
[![MCP](https://img.shields.io/badge/MCP-13%20tools-6366f1)](commands.md#7-cuprum_mcp-tool-surface-13-tools)
[![Catalog](https://img.shields.io/badge/catalog-137%20tools-22c55e)](registry/data/electronics-tools.json)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)

**Cuprum** is a local-first, Rust-powered engineering workstation and single-cluster HPC control plane. It keeps **137 electronics, semiconductor/TCAD, RTL/FPGA, embedded, RF/DSP, robotics, and AI/ML tools** isolated, version-pinned, reproducible, and safely callable by engineers, CI pipelines, and AI orchestrators like **[CIRCUIT](https://github.com/callmetechnophile/circuit)** and **Google ADK**.

> **Complete CLI, MCP, API, Redis & NATS reference:** [`commands.md`](commands.md)

---

## Architecture

```mermaid
flowchart LR
    subgraph Clients["Engineers & AI Agents"]
        CLI["cuprum CLI (Rust)"]
        CIRCUIT["CIRCUIT / Google ADK"]
    end

    subgraph Control["Cuprum Control Plane (Rust)"]
        DAEMON["cuprumd (local IPC)"]
        CTRL["cuprum_controller\n(mTLS + /metrics + Admin Panel)"]
        MCP["cuprum_mcp\n(13 stdio MCP tools)"]
        REG["Tool Registry (137)\n& DAG Resolver"]
        DB[("SQLite WAL\nState & Service Requests")]
    end

    subgraph Infra["Optional Loopback Infrastructure"]
        REDIS[("Redis 7\ncuprum:* namespaces")]
        NATS["NATS JetStream\ncuprum.* subjects"]
        PROM["Prometheus / Grafana\nscrapes /metrics"]
    end

    subgraph Exec["Isolated Execution Plane"]
        POD["Rootless Podman / Buildah\n(cgroups v2, cap-drop ALL)"]
        SCHED["OpenPBS / Slurm Adapters"]
        AGENT["cuprum_agent\n(persistent mTLS + spool)"]
    end

    CLI <--> DAEMON --> REG
    CIRCUIT <--> MCP --> DB
    CIRCUIT --> CTRL
    CTRL --> DB
    CTRL --> NATS
    PROM --> CTRL
    DAEMON --> REDIS
    CIRCUIT --> REDIS
    REG --> POD
    CTRL <--> AGENT
    SCHED --> POD
```

### Key Capabilities

| Area | What Cuprum Provides |
|---|---|
| **137-Tool Registry & DAG Resolver** | Structured metadata across 11 domains with `cuprum tool connect <id>` and `cuprum tool manifest` emitting exact MCP, CLI, Redis, NATS, and Admin API bindings per tool |
| **Rootless OCI Isolation** | Podman/Buildah execution with `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none` default, digest-pinned images, and explicit opt-in scoped GPU/MPI/RDMA |
| **Production HPC Daemons** | `cuprum_controller` (mTLS, bounded connections, stale-node reaper, `/metrics`, `/healthz`) and `cuprum_agent` (persistent heartbeat loop, exponential backoff, bounded SQLite spool) |
| **OpenPBS & Slurm Adapters** | `scheduler-engine` implements `SchedulerAdapter` for both OpenPBS (`qstat`/`qsub`) and Slurm (`sinfo`/`squeue`/`sbatch`/`scancel`) with direct argv execution and idempotency tagging |
| **Namespaced Redis + Disk Cache** | Disjoint `cuprum:{tool,sim,agent,circuit,admin}:*` keys (zero collision with CIRCUIT's `circuit:awareness:*`) + quota-bounded LRU SHA-256 disk cache |
| **NATS JetStream Event Bus** | Canonical `cuprum.tools.*`, `cuprum.jobs.*`, `cuprum.circuit.*`, `cuprum.admin.requests.*` events with automatic local fallback ring |
| **Lightweight Admin Panel** | Loopback-only, constant-time Bearer-auth REST API + zero-build embedded HTML/JS dashboard storing every client, CIRCUIT, and ADK service request in SQLite |
| **Monitoring & Host Bootstrap** | Ready-to-use Prometheus/Grafana configs (`deployment/monitoring/`), hardened systemd units, RPM spec & `.deb` script (`packaging/hpc/`, `distribution/linux/`), and host-bootstrap-only Ansible (`deployment/ansible/`) |

---

## Quick Start

### 1. Build & Test (Linux / WSL2 Debian)

```bash
export CARGO_TARGET_DIR=/path/to/target
cargo fmt --manifest-path core/rust/Cargo.toml --all -- --check
cargo clippy --manifest-path core/rust/Cargo.toml --workspace --all-targets --all-features --locked -- -D warnings
cargo test --locked --manifest-path core/rust/Cargo.toml --workspace --all-features
```

### 2. Inspect Tools & CIRCUIT Connection Descriptors

```bash
# Connection descriptor for a single tool with task purpose
cuprum tool connect verilator --purpose "RTL lint and simulation"

# Full connection manifest across all 137 canonical tools (or filter by category)
cuprum tool manifest
cuprum tool manifest --category ic_design

# Inspect disjoint Redis namespaces & CIRCUIT integration contract
cuprum cache namespaces
cuprum circuit bridge
```

### 3. Run the HPC Controller with Metrics, Admin Panel & NATS

```bash
cuprum_controller \
  --listen 127.0.0.1:8443 \
  --db /var/lib/cuprum/controller.db \
  --ca /etc/cuprum/pki/ca.pem \
  --cert /etc/cuprum/pki/controller.pem \
  --key /etc/cuprum/pki/controller.key \
  --metrics-listen 127.0.0.1:9108 \
  --admin-listen 127.0.0.1:8444 \
  --admin-token-file /etc/cuprum/admin.token \
  --nats-addr 127.0.0.1:4222
```

Manage service requests from the CLI (or open `http://127.0.0.1:8444/` in your browser):

```bash
cuprum admin list --token-file /etc/cuprum/admin.token
cuprum admin submit --tool verilator --action simulate --project my-soc --token-file /etc/cuprum/admin.token
cuprum admin approve <request_id> --by maintainer --token-file /etc/cuprum/admin.token
```

### 4. Connect CIRCUIT (`callmetechnophile/circuit`)

```bash
cuprum_mcp \
  --db /var/lib/cuprum/controller.db \
  --cluster-id <cluster-uuid> \
  --client-id <registered-client-uuid> \
  --registry registry/data/electronics-tools.json
```

All **137 / 137** canonical tools are discoverable via CIRCUIT's `CuprumBridgeService` → `cuprum_mcp`, with Redis `cuprum:*` caching, NATS `cuprum.admin.requests.pending` notifications, and fail-closed `approval_id` + `idempotency_key` checks on mutations.

---

## 21-Crate Rust Workspace (`core/rust/Cargo.toml`)

- **Core, CLI & IPC:** `cuprum-core`, `cuprum-cli`, `ipc-server`, `registration-server`
- **Registry, Environment & Containers:** `registry-engine`, `resolver-engine`, `version-discovery-engine`, `tool-library`, `environment-engine`, `container-manager`
- **Policy, Security & Execution:** `execution-policy`, `security-manager`, `workload-analyzer`, `scheduler-engine`, `result-manager`
- **Storage, Telemetry & Transfer:** `storage-manager`, `telemetry-engine`, `transfer-manager`, `colab-manager`
- **HPC Control Plane, Admin & MCP:** `hpc-contracts`, `hpc-control-plane`

## Repository Layout

| Path | Contents |
|---|---|
| `core/rust/` | 21-crate Rust workspace, CLI, daemon, HPC controller/agent, MCP server |
| `adapters/` | External Python adapters (Google Drive, Google Colab, CIRCUIT/ADK bridge) |
| `registry/` | Canonical 137-tool JSON registry, schemas & validation |
| `deployment/` | Prometheus/Grafana monitoring configs & host-bootstrap Ansible playbook |
| `packaging/hpc/` | Hardened systemd units (`cuprum-controller`, `cuprum-agent`) & RPM spec |
| `distribution/linux/` | Debian `.deb` packaging scripts (`build-hpc-deb.sh`) |
| `docs/` & `reports/` | Architecture docs, security hardening, and qualification evidence |
| `tests/` | Integration, packaging, adapter, and adversarial test suites |
| `commands.md` | Complete AI-agent-friendly command, MCP, API, Redis & NATS table |

## Qualification Boundaries & Security

- Primary qualified target: **Debian 13 `amd64`** (Linux / WSL2).
- Core security defaults: rootless Podman, `--cap-drop=ALL`, `no-new-privileges`, loopback-only Redis/NATS/Admin Panel/metrics, constant-time Bearer token auth, mTLS node identities, and secret redaction across logs and MCP outputs.
- Hardware passthrough (GPU/MPI/RDMA/USB) is strictly opt-in and scoped; never falls back to `--privileged`.
- Live multi-node OpenPBS/Slurm clusters, InfiniBand fabrics, and multi-host Ansible rollouts require real cluster hardware and are documented as `NOT TESTED` / `BLOCKED` in single-node CI/WSL2 runs.

## License

[MIT](LICENSE)
