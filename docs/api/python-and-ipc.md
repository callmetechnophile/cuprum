# Cuprum Python API & Rust IPC Reference

## Unix Domain Socket Protocol (`1.0`)

`cuprumd` listens at `/run/cuprum/cuprum.sock` inside Debian WSL2 and processes newline-delimited JSON messages:

```json
{
  "protocol_version": "1.0",
  "request_id": "550e8400-e29b-41d4-a716-446655440000",
  "operation": "analyze_workload",
  "payload": {
    "tool_id": "devsim",
    "input_file_size_mb": 25.0
  }
}
```

Supported operations:
- `health`
- `load_registry`
- `get_category`
- `get_tool`
- `export_registry_json`
- `inspect_environment`
- `storage_status`
- `analyze_workload`
- `confirm_execution`
- `job_status`
- `cancel_job`
- `validate_hybrid_workflow`

## Python `CuprumClient` Example

```python
from cuprum_api import CuprumClient, format_routing_prompt

client = CuprumClient()
registry = client.registry.load()
tcad_tools = client.registry.get_category("semiconductor_tcad")

result = client.router.route_with_confirmation(
    "devsim",
    prompt_fn=lambda decision: input(format_routing_prompt(decision) + "\n> "),
    input_file_size_mb=40.0,
    mesh_elements=1_000_000,
)
```

## CLI Commands

```bash
python3 -m cli.main health
python3 -m cli.main env
python3 -m cli.main storage
python3 -m cli.main category semiconductor_tcad
python3 -m cli.main analyze devsim --input-mb 40 --mesh-elements 1000000
python3 -m cli.main route devsim --input-mb 40 --mesh-elements 1000000
python3 -m cli.main drive connect "https://drive.google.com/drive/folders/<FOLDER_ID>" --sync-mode manual
python3 -m cli.main drive capabilities
python3 -m cli.main drive sync registry/data/electronics-tools.json
```

## Google Drive User-Defined Folder Connection

- Uses `https://www.googleapis.com/auth/drive.file` as the default OAuth2 scope and requires explicit Google Picker / user selection authorization (`authorize_folder_via_picker`) before accessing a supplied folder URL.
- Inspects Drive API v3 `capabilities` (`canListChildren`, `canAddChildren`, `canEdit`, `canDelete`), verifies read/write operations without deleting user files, initializes `cuprum/{registry,schemas,configs,backups}`, and persists non-secret sync settings locally in YAML (`cuprum_drive_sync.yaml`).
- Performs atomic `.tmp` upload + finalization with SHA-256 verification and conflict detection while keeping local SQLite as the primary working registry.
