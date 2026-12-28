# CUPRUM Commands & Interfaces Reference

Machine-readable and human-friendly command map for developers and AI agents working with **Cuprum** (`callmetechnophile/cuprum`).

> **Note:** Core orchestration, sandboxing, and policy live strictly in Rust (`cuprum`, `cuprumd`, `cuprum_controller`, `cuprum_agent`, `cuprum_mcp`). External cloud and CIRCUIT/Google ADK bridges live in `adapters/`.

---

## 1. Workstation & Lifecycle CLI (`cuprum`)

| Command | Purpose | Requires Daemon? |
|---|---|---|
| `cuprum` | Show workstation status & pending notifications | Yes |
| `cuprum --activate [--no-graphics] [--json]` | Initialize and start the Cuprum platform + `cuprumd` daemon | Bootstraps |
| `cuprum --version \| -V \| version` | Print Cuprum version & update policy | No |
| `cuprum status` | Show workspace, daemon, container & update status | Yes |
| `cuprum health` | Check Rust daemon health & schema version | Yes |
| `cuprum doctor` | Run Rust workspace, Podman & Linux/WSL2 diagnostics | Yes |
| `cuprum architecture` | Multi-layer hardware/execution/container architecture report | Yes |
| `cuprum platform` | Inspect Linux distro, libc, init, package manager, kernel & support tier | Yes |
| `cuprum preflight [<pod\|tool>]` | Check common, pod, conflict & runtime readiness | Yes |
| `cuprum env` | Discover local OS, distro, RAM, disk, Podman & CUDA | Yes |
| **`cuprum monitor [--interval-ms 1000] [--iterations <n>] [--once] [--json]`** | **Live 1-second device stats: CPU %, RAM, GPU util/VRAM, network RX/TX rate, SSH details, host/OS/kernel/uptime (NDJSON with `--json`)** | **No** |
| `cuprum storage [cleanup ...]` | Inspect 50 GB cache budget or preview/clean cache buckets | Yes |
| `cuprum diagnostics [--out <file>]` | Export secret-redacted diagnostic bundle | Yes |
| `cuprum config get \| set [flags]` | Read/update workspace, projects, results & WSL paths | Yes |
| `cuprum shutdown [--no-backup]` | Clean shutdown flushing SQLite session + backup | Yes |
| `cuprum uninstall` | Show/guide data-preserving uninstallation | No |
| `cuprum backup create \| list` | Create or list verified SHA-256 `.tar.gz` backups | Yes |
| `cuprum restore <archive> [--sha256 ..] [--target-workspace ..]` | Restore a verified backup archive | Yes |

---

## 2. Engineering Tool Library, Resolution & Per-Tool Connection (`137` Canonical Tools)

| Command | Purpose | Requires Daemon? |
|---|---|---|
| `cuprum library list` | List all canonical tools in the registry | Yes |
| `cuprum library categories` | List all 11 engineering tool categories | Yes |
| `cuprum library search <query>` | Search tools by name, ID, or purpose | Yes |
| `cuprum library inspect <tool_id>` | Inspect full registry metadata for a tool | Yes |
| `cuprum category <category_id>` | List tools in a specific category | Yes |
| `cuprum query <search>` | Search registry tools | Yes |
| `cuprum tool list` | List installed/tracked tools | Yes |
| `cuprum tool status <tool_id>` | Show installation/verification status of a tool | Yes |
| **`cuprum tool connect <tool_id> [--purpose <text>] [--registry <path>]`** | **Emit JSON connection descriptor (purpose, MCP binding, Redis namespaces, NATS subject, Admin API, exact CLI commands) for CIRCUIT/agents** | **No** |
| **`cuprum tool manifest [--category <id>] [--registry <path>]`** | **Emit full connection manifest for all 137 canonical tools (or one category)** | **No** |
| `cuprum tool install <tool_id> [--execute] [--edition <ed>]` | Plan or execute isolated tool installation | Yes |
| `cuprum tool uninstall <tool_id> [--execute] [--force]` | Plan or uninstall a tool safely | Yes |
| `cuprum tool rollback <tool_id> [--execute]` | Roll back a tool to its prior preserved version | Yes |
| `cuprum tool update <tool_id> [--execute]` | Update an installed tool | Yes |
| `cuprum tools inspect\|install\|uninstall\|rollback <tool_id>` | Demand-driven container/digest tool lifecycle | Yes |
| `cuprum resolve <tool_id>...` | Resolve topological dependency order | Yes |
| `cuprum resolve-pod <pod> [--tools a,b] [--offline]` | Resolve pod APT/Python packages & lockfile conflicts | Yes |
| `cuprum analyze <tool_id>` | Analyze workload footprint & routing options | Yes |
| `cuprum route <tool_id>` | Evaluate execution routing & confirm | Yes |
| `cuprum update check\|list\|inspect\|history\|schedule\|defer\|ignore\|all` | Metadata-only update discovery & batch update control | Yes |
| `cuprum schema status \| sync [--check]` | Inspect pod schema drift or sync tool requirements & pods | Fallback works offline |
| `cuprum containers list \| build <cat>` | List local Podman digests or Buildah-build category image | Yes |
| `cuprum notifications [--banner]` | Inspect startup update notifications | Yes |

---

## 3. Projects, Context Graph, Policy, Agents & Execution

| Command | Purpose |
|---|---|
| `cuprum projects create\|list\|get\|add-tool` | Manage local engineering projects in SQLite |
| `cuprum --project n\|o\|ls\|d <name> [--confirm]` | Create, open active context, list, or staged-delete project |
| `cuprum --mutation status\|activate\|deactivate\|restrict\|capabilities` | Inspect or toggle project-scoped Mutation Mode policy |
| `cuprum context status\|reconcile\|query\|traverse\|tombstone\|purge\|export\|import` | Query, reconcile, and export project-scoped context graph |
| `cuprum agent creds\|select\|session\|invoke\|cancel\|logs` | Provider-neutral agent gateway credentials & sessions |
| `cuprum --device ls [--project <name>]` | List local & ACL-scoped connected hardware devices |
| `cuprum --config [--human \| --json]` | Inspect local hardware/OS/runtime telemetry |
| `cuprum --connected --acc ls\|edit` | List or manage connected external accounts |
| `cuprum --ssh <profile> [--user <u>]` | Open pinned-host SSH identity session |
| `cuprum env plan\|open\|status\|resize\|cleanup\|reconcile\|audit` | Resource-aware project environment admission & cleanup |
| `cuprum cuda status \| plan --tool <t> [--authorize] [--require-cuda] [--vram-mb N]` | Inspect NVIDIA CUDA readiness & authorized GPU plan |
| `cuprum rocm status \| plan --tool <t> [--authorize] [--require-rocm] [--vram-mb N]` | Inspect AMD ROCm readiness & authorized scoped `/dev/kfd` + `/dev/dri/renderD*` GPU plan |
| `cuprum jobs list\|submit\|inspect\|cancel\|retry\|logs\|queue` | Manage persistent local SQLite job scheduler |
| `cuprum cancel <job_id>` | Cancel a running job & terminate child PID |
| `cuprum session status\|start\|events` | View or create persistent workstation sessions |

---

## 4. HPC, Admin Panel, Cache & CIRCUIT Integration CLI

| Command | Purpose |
|---|---|
| `cuprum hpc inventory` | Read-only Linux host inventory (`H1`) |
| `cuprum hpc preflight` | Rootless Podman/cgroups v2/userns preflight gate |
| `cuprum hpc scheduler --backend <openpbs\|slurm> ...` | Query/submit/reconcile OpenPBS (`qstat`/`qsub`) or Slurm (`sinfo`/`squeue`/`sbatch`) |
| `cuprum hpc exec-in-pbs ...` | Execute rootless Podman strictly inside an active PBS allocation |
| `cuprum hpc accounting --db <sqlite> [--scope <uuid>] [--prometheus] [--json]` | Query resource accounting & export Prometheus OpenMetrics |
| `cuprum hpc provenance ...` | Inspect immutable execution provenance records |
| `cuprum hpc mcp ...` | Run or inspect `cuprum_mcp` stdio server configuration |
| `cuprum hpc bootstrap ...` | H8 new-cluster bootstrap & deployment profiles |
| **`cuprum admin list [--status <s>] [--source <src>] [--url <url>] [--token-file <path>]`** | **List client/CIRCUIT/ADK service requests from Admin Panel API** |
| **`cuprum admin submit --tool <id> [--action <a>] [--project <p>] [--reason <r>]`** | **Submit a tracked service request to the Admin Panel** |
| **`cuprum admin approve <id> [--by <actor>] [--reason <r>]`** | **Approve a pending service request (audited + emits NATS event)** |
| **`cuprum admin reject <id> [--by <actor>] [--reason <r>]`** | **Reject a pending service request (audited + emits NATS event)** |
| **`cuprum cache namespaces`** | **Print disjoint `cuprum:*` Redis namespaces vs. `circuit:awareness:*`** |
| **`cuprum cache key <tool\|sim\|agent\|circuit\|admin> <scope_or_id> [key]`** | **Build a validated Cuprum-owned Redis key** |
| **`cuprum cache health [--host 127.0.0.1] [--port 6379]`** | **Live loopback Redis `PING` health probe** |
| **`cuprum circuit status \| bridge`** | **Print full CIRCUIT ↔ Cuprum MCP, Redis, NATS, and Admin API contract** |

---

## 5. Auth, Cloud Adapters & Release Verification

| Command | Purpose |
|---|---|
| `cuprum auth login\|status\|accounts\|switch\|logout\|revoke\|configure` | User-owned OAuth2/OIDC multi-account management |
| `cuprum drive status\|account\|history\|auth\|picker\|connect\|initialize\|sync\|list\|conflicts\|resolve-conflict\|disconnect\|revoke` | External Google Drive adapter via Rust core |
| `cuprum colab detect\|capabilities\|auth\|sessions\|new\|exec\|notebook\|upload\|download\|ls\|logs\|stop` | External Google Colab CLI adapter via Rust core |
| `cuprum release verify --manifest <file> --artifact <tar> --arch <amd64\|arm64> [...]` | Verify checksums, signatures, signing identity, arch & provenance |
| `cuprum provision [install-prereqs --approve]` | Inspect provisioning status or install missing prereqs |
| `cuprum register` / `cuprum registration ...` | Local web registration & onboarding status |
| `cuprum profile ...` / `cuprum credentials ...` | Local profile & encrypted credential management |

---

## 6. Control-Plane Service Binaries

| Binary | Key Flags | Purpose |
|---|---|---|
| `cuprum_controller` | `--listen <addr> --db <path> --ca <pem> --cert <pem> --key <pem> [--cluster-id <uuid>] [--cluster-name <name>] [--manifest <json> \| --manifest-sha256 <sha256:...>] [--max-connections <n>] [--stale-after-secs <n>] [--reap-interval-secs <n>] [--metrics-listen <addr>] [--admin-listen <addr> --admin-token-file <path>] [--nats-addr <host:port>]` | Single-cluster mTLS control-plane daemon with bounded connection cap, stale-node reaper, Prometheus `/metrics` & `/healthz`, optional NATS JetStream publisher, and embedded Admin Panel UI |
| `cuprum_agent` | `--controller <addr> --server-name <dns> --cluster-id <uuid> --node-id <uuid> --agent-id <uuid> --ca <pem> --cert <pem> --key <pem> [--role execution\|login\|control] [--hostname <name>] [--spool <db>] [--interval-secs <n>] [--once]` | Unprivileged persistent node agent with exponential backoff, real hostname/`boot_id`, bounded SQLite spool, and allowlisted command execution |
| `cuprum_mcp` | `--db <sqlite_path> --cluster-id <uuid> --client-id <uuid> [--registry <json>] [--mock-openpbs]` | Fail-closed stdio JSON-RPC 2.0 MCP server exposing read-only inspection + approval-gated mutations |

---

## 7. `cuprum_mcp` Tool Surface (`13` Tools)

| MCP Tool | Scope | Purpose |
|---|---|---|
| `list_clusters` | `read_only` | List registered HPC clusters |
| `list_nodes` | `read_only` | List nodes and staleness/health in a cluster |
| `get_node_resources` | `read_only` | Inspect CPU/RAM/GPU inventory for a node (`node_id`) |
| `get_cluster_capacity` | `read_only` | Query live cluster capacity via scheduler |
| `list_queues` | `read_only` | List available scheduler queues/partitions |
| `list_jobs` | `read_only` | List active/recent scheduler jobs |
| `get_job_status` | `read_only` | Get normalized state for `pbs_job_id` |
| `get_job_allocation` | `read_only` | Get allocated nodes/resources for `pbs_job_id` |
| `get_resource_utilization` | `read_only` | Read bounded accounting utilization (`scope_id`) |
| `search_engineering_tools` | `read_only` | Search all 137 canonical tools (`query`, `limit`) |
| `get_execution_provenance` | `read_only` | Fetch immutable provenance for `workload_id` |
| `submit_workload` | `submit/admin` + `approval_id` + `idempotency_key` | Submit digest-pinned workload to scheduler |
| `cancel_workload` | `submit/admin` + `approval_id` | Cancel an authorized running workload |

---

## 8. HTTP Endpoints, Redis Namespaces & NATS JetStream Subjects

| Surface | Endpoint / Key / Subject | Auth / Rule | Purpose |
|---|---|---|---|
| Metrics | `GET /metrics`, `GET /healthz` | Loopback (`127.0.0.1:9108`) | Prometheus OpenMetrics scrape & liveness |
| Admin UI | `GET /` | Loopback (`127.0.0.1:8444`) | Embedded zero-build HTML/JS Admin Panel |
| Admin API | `GET/POST /api/admin/requests`, `POST /api/admin/requests/{id}/{approve\|reject}` | Constant-time `Bearer <token>` | Durable SQLite service request queue & decisions |
| Redis (Tool) | `cuprum:tool:{tool_id}:{key}` | Loopback, ≤1 MiB metadata | Tool catalog & version cache |
| Redis (Sim) | `cuprum:sim:{sha256}` | Loopback, ≤1 MiB metadata | Deterministic simulation cache pointers (binaries on disk) |
| Redis (Agent) | `cuprum:agent:{run_id}:{key}` | Loopback, `SET NX EX` | ADK / autonomous loop working state & leases |
| Redis (CIRCUIT) | `cuprum:circuit:{project_id}:{key}` | Loopback (disjoint from `circuit:awareness:*`) | CIRCUIT bridge handoff metadata |
| Redis (Admin) | `cuprum:admin:{request_id}` | Loopback | Hot admin request status cache |
| NATS Tools | `cuprum.tools.{tool_id}.{event}` | Loopback (`127.0.0.1:4222`) | Tool lifecycle events |
| NATS Jobs | `cuprum.jobs.{state}` | Loopback | Job state transitions |
| NATS CIRCUIT | `cuprum.circuit.{project_id}.{event}` | Loopback | CIRCUIT loop/handoff events |
| NATS Admin | `cuprum.admin.requests.{state}` | Loopback | Service request events (`pending`, `approved`, `rejected`) |
