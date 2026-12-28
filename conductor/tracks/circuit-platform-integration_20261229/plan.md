# Plan: Cuprum ↔ CIRCUIT Integration, NATS, Redis, Monitoring, Ansible & Admin Panel

- [x] **1. Namespaced Redis Cache + SHA-256 Disk Eviction (`storage-manager`)**
  - Add `CacheNamespace` enum (`Tool`, `Sim`, `Agent`, `Circuit`, `Admin`) producing strict disjoint `cuprum:<ns>:<scope>:<key>` keys (never colliding with CIRCUIT's `circuit:awareness:*`).
  - Add lightweight RESP2 client / loopback-gated cache adapter with graceful offline fallback and `ContentAddressedCache` (SHA-256 disk store with max-byte quota + LRU eviction).
  - Add unit tests proving namespace isolation, LRU eviction, quota enforcement, and offline fallback.

- [x] **2. NATS JetStream Event Bus Abstraction (`hpc-control-plane`)**
  - Add `EventBus` trait + `NatsEvent` envelope + subject builders (`cuprum.tools.*`, `cuprum.jobs.*`, `cuprum.circuit.*`, `cuprum.admin.requests.*`).
  - Provide `LocalFallbackEventBus` (SQLite/memory ring) + optional TCP/NATS JetStream publisher config, degrading gracefully when NATS is offline.
  - Add unit tests for subject routing, serialization, and fallback delivery.

- [x] **3. Lightweight Admin Panel & Service Request Store (`hpc-control-plane`)**
  - Extend `ControllerStore` with SQLite `service_requests` table (`pending`, `approved`, `rejected`, `running`, `completed`, `failed`) + audit fields.
  - Add `start_admin_http_server` with constant-time bearer token auth (`--admin-listen`, `--admin-token-file`), JSON REST API (`/api/admin/requests`), and embedded zero-build HTML/JS Admin Panel UI (`/`).
  - Add integration tests covering auth rejection, request creation, approve/reject transitions, and HTML serving.

- [x] **4. CIRCUIT & Google ADK Python Adapter (`adapters/circuit/`)**
  - Add `adapters/circuit/circuit_bridge.py` connecting CIRCUIT MCP (`orchestrator_start/assign/tick/complete`) and Google ADK parallel/loop agents to `cuprum_mcp` and `cuprum:circuit:*` / `cuprum:agent:*` cache keys.
  - Include bounded loop guards (`max_iterations`, cache-hit short-circuit, timeout) and secret redaction.
  - Add unit tests in `tests/test_circuit_adapter.py` (offline mocked + schema validation).

- [x] **5. Prometheus/Grafana Config & Ansible Bootstrap (`deployment/`)**
  - Add `deployment/monitoring/{prometheus.yml,alerts.yml,grafana-dashboard.json}`.
  - Add `deployment/ansible/{inventory.example.ini,bootstrap.yml}` strictly for host/OS bootstrap (Podman, `subuid`/`subgid`, users, systemd units, optional Redis/NATS/Prometheus).
  - Add YAML/syntax validation tests in `tests/test_deployment_configs.py`.

- [x] **6. Full Verification & Summary**
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace --all-features`, and `pytest -ra tests/test_circuit_adapter.py tests/test_deployment_configs.py tests/test_hpc_packaging.py`.
  - Update `conductor/tracks.md` and report exact executed results plus honest live-service boundaries (Redis/NATS/Prometheus/CIRCUIT live endpoints).
