# Core Data Flows

Cuprum coordinates tool readiness, container execution, workload analysis, and metadata persistence without shell-string injection or duplicated profile definitions. Both Rust (`workload-analyzer`) and Python (`workloads/analyzers/footprint_analyzer.py`) consume the single canonical `workloads/profiles/tool_profiles.json` file.

## 4. Demand-Driven Tool Installation Flow

```mermaid
sequenceDiagram
    participant User as Builder CLI
    participant Core as Rust CuprumEngine
    participant DB as SQLite (cuprum_state)
    participant Podman as Podman / Buildah / Skopeo

    User->>Core: IPC tool_install (tool_id, execute_build)
    Core->>DB: Query tool_installations & approved version
    Core->>Podman: podman images --digests --format json
    alt Matching installed version & image digest found
        Core-->>User: action="reused" (skip redundant build/pull)
    else Missing image or version mismatch
        Core->>Core: Validate Containerfile & proprietary license rules
        Core->>Podman: buildah bud -f Containerfile -t localhost/<cat>:latest
        Core->>Podman: podman images --digests --format json
        Core->>DB: Persist tool_installations + container_images digest
        Core-->>User: action="installed" or "updated"
    end
```

## 5. Rootless Container Lifecycle

```mermaid
flowchart LR
    Resolve["Resolve Dependencies & Hardware Access Check"] -->|"Explicit grant required for USB/JTAG/GPU"| Plan["ContainerInvocationPlan (rootless Podman args array)"]
    Plan -->|"Transition job: Preparing -> Running"| Spawn["Spawn subprocess (no shell interpolation) + record PID"]
    Spawn -->|"Timeout or cancel_job IPC"| Kill["Terminate PID (SIGTERM / taskkill)"]
    Spawn -->|"Exit code captured"| Collect["Persist PersistentExecutionProvenance in SQLite"]
    Collect -->|"Save image digest, Podman version, IO counts"| Event["Append activity_events row"]
```
