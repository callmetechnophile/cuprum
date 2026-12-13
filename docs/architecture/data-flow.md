# Core Data Flows & External Adapter Sequence

Cuprum enforces single-plane execution in Rust across local container runs, project creation, demand-driven tool installation, and external API dispatch.

## Rust -> Python External Service Lifecycle

Every Google OAuth, Drive, or Colab call follows this strict 8-step sequence:
1. Rust validates the request payload and checks allowlisted `service.operation`.
2. Rust validates user authorization, storage budget, and execution policy.
3. Rust constructs a versioned `ExternalAdapterRequest` (`protocol_version = "1.0"`, zero secrets in payload).
4. Python executes ONLY the requested external SDK/CLI call inside `adapters/external_adapter.py`.
5. Python translates external API errors and returns a structured `ExternalAdapterResponse`.
6. Rust validates `protocol_version`, `request_id`, and rejects any leaked secret fields.
7. Rust applies retry policy strictly to idempotent operations (`execute_script` is never retried blindly).
8. Rust persists state updates in SQLite and appends a secret-redacted `activity_events` row.

## 4. Demand-Driven Tool Installation Flow

```mermaid
sequenceDiagram
    participant User as Builder (Rust CLI)
    participant Core as Rust CuprumEngine
    participant DB as SQLite (cuprum_state)
    participant Podman as Podman / Buildah / Skopeo

    User->>Core: cuprum tools install <tool_id>
    Core->>DB: Query tool_installations & approved version
    Core->>Podman: podman images --digests --format json
    alt Matching installed version & image digest found
        Core-->>User: action="reused" (skip redundant build/pull)
    else Missing image or version mismatch
        Core->>Core: Validate Containerfile & proprietary license rules
        Core->>Podman: buildah bud -f Containerfile -t localhost/<cat>:latest
        Core->>DB: Persist tool_installations + container_images digest
        Core-->>User: action="installed" or "updated"
    end
```

## 5. External Adapter Dispatch Diagram

```mermaid
sequenceDiagram
    participant Rust as Rust CuprumEngine
    participant Bridge as external_adapter.rs
    participant Py as adapters/external_adapter.py
    participant Cloud as Google OAuth / Drive / Colab

    Rust->>Bridge: invoke_external_service(service, op, idempotent, payload)
    Bridge->>Bridge: Validate service allowlist & zero secrets
    Bridge->>Py: JSON Request on stdin (timeout enforced)
    Py->>Cloud: Execute OAuth2 / Drive v3 / Colab CLI call
    Cloud-->>Py: Response / Error
    Py-->>Bridge: Structured ExternalAdapterResponse JSON
    Bridge->>Bridge: Validate protocol_version, request_id, retryable?
    Bridge-->>Rust: Validated Data (or fail-closed without corrupting SQLite)
    Rust->>Rust: Persist SQLite state + redacted activity_events
```
