# Specification: Cuprum ↔ CIRCUIT Integration, NATS JetStream, Namespaced Redis, Monitoring, Ansible Bootstrap & Lightweight Admin Panel

**Track ID:** `circuit-platform-integration_20261229`  
**Status:** DRAFT — awaiting user approval before implementation  
**Related Repo:** `https://github.com/callmetechnophile/circuit` (MCP + SurrealDB + Redis `circuit:awareness:*`)

## 1. Goal

Make **Cuprum** the execution, simulation, tool-orchestration, caching, monitoring, and service-request governance platform for **CIRCUIT** (`callmetechnophile/circuit`) and **Google ADK** autonomous multi-agent loops—while keeping Cuprum's Rust core lightweight, fail-closed, and resilient when optional external services (Redis, NATS JetStream, Prometheus) are offline.

## 2. Architecture & Component Boundaries

```text
CIRCUIT (callmetechnophile/circuit) / Google ADK Agents
        │  MCP (cuprum_mcp) & HTTP Service Requests
        ▼
┌──────────────────────────────────────────────────────────┐
│ Cuprum Control Plane (Rust)                              │
│  ├─ cuprum_mcp        (tool/sim/cache/request MCP tools) │
│  ├─ cuprum_controller (mTLS + /metrics + Admin Panel)    │
│  ├─ ServiceRequestStore (SQLite durable audit & queue)   │
│  ├─ CacheManager      (Namespaced Redis + SHA-256 disk)  │
│  └─ EventBus          (NATS JetStream + SQLite fallback) │
└───────┬──────────────────────────┬───────────────────────┘
        │                          │
        ▼                          ▼
  Rootless Podman / OpenPBS / Slurm   Prometheus / Grafana
  (cgroups v2 memory & PID limits)    (scrapes /metrics)

Ansible (deployment/ansible/) ──► Host/OS bootstrap ONLY (Podman, subuid/subgid, systemd, PKI)
```

## 3. Core Subsystems

### 3.1 Namespaced Redis Cache + Content-Addressed Disk Store (`storage-manager`)
- Shared loopback Redis instance (`127.0.0.1:6379`) compatible with CIRCUIT (zero collision with CIRCUIT's `circuit:awareness:*` keys).
- Strict disjoint key namespaces enforced in code:
  - `cuprum:tool:{tool_id}:{key}` — tool metadata, versions, resolution cache
  - `cuprum:sim:{sha256}` — simulation/workload cache metadata & pointers (never large binaries in Redis)
  - `cuprum:agent:{run_id}:{key}` — Google ADK / autonomous loop state & `SET NX EX` leases
  - `cuprum:circuit:{project_id}:{key}` — CIRCUIT bridge correlation & handoff pointers
  - `cuprum:admin:{request_id}` — hot request-status cache
- Large outputs/waveforms/artifacts live exclusively in a content-addressed SHA-256 filesystem cache with configurable max disk quota and LRU eviction (never deleting user-owned project outputs).
- Graceful degradation: when Redis is unreachable or disabled, operations fall back to local SQLite/disk without crashing.

### 3.2 NATS JetStream Event Bus (`hpc-control-plane` / `scheduler-engine`)
- Subjects:
  - `cuprum.tools.{tool_id}.{event}` (install/verify/update/run lifecycle)
  - `cuprum.jobs.{state}` (submitted/running/completed/failed/cancelled)
  - `cuprum.circuit.{project_id}.{event}` (handoffs & loop ticks)
  - `cuprum.admin.requests.{state}` (created/approved/rejected)
- Minimal client/protocol abstraction with explicit **graceful local fallback** to the existing SQLite queue when NATS is not configured or unreachable.

### 3.3 CIRCUIT & Google ADK External Adapter (`adapters/circuit/`)
- Strictly in Python (honoring Cuprum's Rust-core separation rule).
- Connects CIRCUIT's MCP / orchestrator (`orchestrator_start`, `orchestrator_assign`, `orchestrator_tick`, `orchestrator_complete`) and Google ADK parallel/loop agents to `cuprum_mcp`.
- Supports bounded autonomous design loops (`max_iterations`, cost/walltime cap, cache-hit short-circuiting on `SHA-256(tool_version + image_digest + inputs + flags)`).
- Reads/writes only `cuprum:circuit:*` and `cuprum:agent:*` namespaces (read-only awareness into `circuit:awareness:*` when configured).

### 3.4 Prometheus Monitoring & Grafana Stack (`deployment/monitoring/`)
- `prometheus.yml` scraping `cuprum_controller` (`/metrics`), `node_exporter`, and Podman/cAdvisor exporter.
- `alerts.yml` for stale HPC nodes, high queue depth, memory pressure/OOM, cache quota pressure, and failed requests.
- `grafana-dashboard.json` (lightweight cluster + container + cache dashboard).

### 3.5 Ansible Cluster Bootstrap (`deployment/ansible/`)
- Strictly **one-time / idempotent host bootstrap** (no inner-loop tool orchestration overhead):
  - Installs Podman, configures `/etc/subuid` & `/etc/subgid`, creates `cuprum-ctrl` / `cuprum-agent` users, installs `cuprum-controller.service` / `cuprum-agent.service`, optionally deploys Redis/NATS/Prometheus configs, and checks PKI/permissions.

### 3.6 Lightweight Admin Panel (`hpc-control-plane`)
- New SQLite `service_requests` table in `ControllerStore`:
  - `request_id`, `source` (`client` | `circuit` | `adk_agent`), `requester`, `project_id`, `tool_id`, `action`, `requested_resources_json`, `status` (`pending` | `approved` | `rejected` | `running` | `completed` | `failed`), `reason`, `job_id`, `created_at`, `updated_at`, `decided_by`.
- Lightweight HTTP server (`cuprum_controller --admin-listen 127.0.0.1:8444 --admin-token-file <path>`, loopback-only by default):
  - `GET /` — embedded minimal HTML/JS admin dashboard (zero Node/React build step, <25 KB) listing all service requests with filter tabs and one-click Approve/Reject.
  - `GET /api/admin/requests` — filterable JSON list (`?status=&source=`).
  - `POST /api/admin/requests` — create a new service request (used by client CLI / CIRCUIT / ADK).
  - `POST /api/admin/requests/{id}/approve` & `/reject` — authorized decision with audit trail.
  - Protected by constant-time bearer token check (never hardcoded secrets).

## 4. Security & Reliability Constraints
- Redis & NATS default to loopback (`127.0.0.1`) and never expose secrets or unredacted tokens.
- Large binaries stay out of Redis; hard memory & disk eviction limits prevent OOM/disk exhaustion.
- Every Admin Panel mutation requires bearer auth and records `decided_by` + timestamp in SQLite.
- Zero breaking changes to existing CLI, H0–H8 HPC tests, or CIRCUIT's `circuit:awareness:*` Redis keys.
- No fabricated live-cluster/Redis/NATS claims when those services are not running in CI/WSL2.
