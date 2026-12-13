# Cuprum Python Boundary, Google Drive, OAuth & Colab Audit

**Scope**: All modules under `d:\cuprum\adapters\` and `d:\cuprum\interfaces\python\cuprum_api\`, cross-checked against Rust [external_adapter.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/external_adapter.rs) and live Debian `google-colab-cli 0.8.1` output ([live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt#L160-L231)).

**Status Note**: Live Google Drive and live Colab authentication remain **BLOCKED** pending user OAuth session execution; all code-level protocol/signature/CLI bugs below were directly reproduced in source code and offline CLI inspection.

---

## 1. Google Drive Data Flow & Synchronization Architecture

```mermaid
flowchart LR
    CLI["cuprum CLI / RPC Caller"] --> IPC["ipc-server (cuprumd)"]
    IPC --> Core["CuprumEngine (cuprum-core)"]
    Core -->|"adapter_external_op (JSON stdin)"| Bridge["adapters/external_adapter.py"]
    Bridge --> OAuth["cuprum_api/authentication.py"]
    OAuth -->|"BUG: 0777 DrvFs fallback"| Store["/mnt/d/Electronics/secrets/tokens"]
    Bridge -->|"BUG: Stateless DriveAdapter(config_path=None)"| DrivePy["cuprum_api/drive_adapter.py"]
    DrivePy -->|"Missing live sync path in bridge"| DriveV3["google-drive/google_drive_v3.py"]
    DriveV3 -->|"BUG: PATCH non-atomic & returns caller SHA"| GAPI["Google Drive v3 REST API"]
    DrivePy -.->|"Boundary Drift (Local JSON/YAML & .remote_conflict.*)"| LocalFS["Local Disk State"]
```

---

## 2. Boundary Compliance Findings

- **PY-BND-001 (High)**: Residual [adapters/podman/__init__.py](file:///d:/cuprum/adapters/podman/__init__.py#L3-L8) attempts to import removed `.podman_adapter`, throwing `ModuleNotFoundError` on package import (orphaned bytecode remains in `__pycache__`).
- **PY-BND-002 (Medium)**: [drive_adapter.py](file:///d:/cuprum/interfaces/python/cuprum_api/drive_adapter.py#L365-L444) retains local `drive.yaml` config persistence, legacy JSON sync snapshots, direct local `.remote_conflict.*` file writes, and a background `BackgroundDriveSync` Python thread loop rather than delegating state ownership purely to Rust SQLite (`cuprum-core/src/drive.rs`).
- **PY-BND-003 (Low)**: [colab_cli_adapter.py](file:///d:/cuprum/adapters/google-colab/colab_cli_adapter.py#L276-L292) retains an unexposed `build_bootstrap_script` helper, and `interfaces/python/cuprum_api/__pycache__/` contains stale bytecode for already-removed local modules (`client`, `diagnostics`, `job_client`, `registry_client`, `router_client`, `storage_client`, `sync_db`, `workspace`).

---

## 3. Google OAuth 2.0 Integration Findings

- **PY-OAUTH-001 (Critical)**: [external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L171) calls `flow.refresh_access_token(tok.refresh_token, existing=tok)`, which raises `TypeError` because [authentication.py](file:///d:/cuprum/interfaces/python/cuprum_api/authentication.py#L436) defines `refresh_access_token(self, bundle: OAuthTokenBundle)`.
- **PY-OAUTH-002 (Critical)**: `FileCredentialStore.save_token` ([authentication.py](file:///d:/cuprum/interfaces/python/cuprum_api/authentication.py#L538-L545)) writes plaintext JSON tokens, and `_default_credential_store` ([external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L76-L82)) enables `allow_linux_file_fallback=True` pointing at `/mnt/d/Electronics/secrets/tokens`, which exposes `0777` NTFS permissions under live WSL2 ([live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt#L242-L246)). Furthermore, `.token.json` and Windows `.dpapi.bin` formats are incompatible across OS boundaries.
- **PY-OAUTH-003 (Critical)**: `external_adapter.py:144-157` (`build_auth_url` RPC helper) discards generated PKCE `code_verifier` and `state` and binds ephemeral port `0`, making subsequent browser callback validation impossible via RPC.
- **PY-OAUTH-004 (High)**: `_CallbackHandler.do_GET` ([authentication.py](file:///d:/cuprum/interfaces/python/cuprum_api/authentication.py#L348-L362)) sets `done.set()` unconditionally on the very first HTTP GET request (such as `/favicon.ico`), aborting legitimate OAuth redirects with `OAuthStateMismatchError`.
- **PY-OAUTH-005 (Medium)**: `OAuth2ClientConfig.from_installed_json` accepts `"web"` OAuth client types alongside `"installed"`; `from_env` ignores env-suffixed Picker API keys; `is_expired` has zero clock-skew margin; `post_form` omits `TimeoutError`/`socket.timeout` handling; `redact_sensitive_text` misses bare `ya29.*`, `1//*`, `GOCSPX-*`, `AIza*`, and query params `code=` / `code_verifier=`.

---

## 4. Google Drive v3 Backend Findings

- **PY-DRV-001 (Critical)**: [external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L191) instantiates `DriveAdapter` without `config_path`, `oauth_flow`, or `initial_entries`; calling `google_drive.sync_bidirectional` (`L250-L264`) always raises `DriveFolderNotFoundError` at `drive_adapter.py:753` (`Folder-scoped backend requires connect_folder() before syncing`). Google Picker folder grants are missing from Rust's `PERMITTED_OPERATIONS["google_drive"]`, and `--allow-public-link` bypasses Picker grant validation.
- **PY-DRV-002 (High)**: `update_existing_file` ([google_drive_v3.py](file:///d:/cuprum/adapters/google-drive/google_drive_v3.py#L269-L316)) performs two separate `PATCH` requests (media update then `appProperties`), creating partial-update inconsistency on interruption.
- **PY-DRV-003 (High)**: `google_drive_v3.py:310, 363` returns caller-supplied `sha256` instead of the server-computed `sha256Checksum`, silently defeating post-upload verification in `drive_adapter.py:826`.
- **PY-DRV-004 (High)**: `LocalGooglePickerFlow` (`google_drive_v3.py:478-502`) serves an HTML page containing raw `ACCESS_TOKEN` without `Cache-Control: no-store` on any GET request, reads POST bodies without a length cap prior to validating `csrf_state`, and binds `127.0.0.1` while launching `http://localhost:{port}` (risking IPv6 `::1` mismatch).
- **PY-DRV-005 (Medium)**: Sync edge cases in `drive_adapter.py`: updating trashed `drive_file_id` instead of re-creating (`L807`), overwriting/dropping duplicate remote filenames (`L963-L965`), non-recursive `iterdir()` local walk (`L969`), 1-second timestamp conflict filename collisions (`L1051`), and assuming empty `permissions` under `drive.file` for non-owners means `anyone_with_link_editor == False`.

---

## 5. Google Colab Adapter Findings (Verified Against `google-colab-cli 0.8.1`)

- **PY-COLAB-001 (High — Scoped by Rust Allowlist)**: `colab_cli_adapter.py:142-160` matches `\bauth\b` against top-level flag `--auth` in `colab --help` ([live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt#L177)), causing `authenticate()` (`L195-L202`) to run invalid `colab auth --auth oauth2`. Note: Rust `external_adapter.rs` currently blocks `google_colab.authenticate` (`SECURITY_ERROR`, reproduced at [part-d-reproductions.txt](file:///d:/cuprum/audit/evidence/part-d-reproductions.txt#L18)), preventing daemon impact until repaired and allowlisted together.
- **PY-COLAB-002 (High)**: `execute_script` (`L303-L310`) omits `--timeout <sec>` when calling `colab exec`, causing Colab CLI to fall back to its 30s default idle cutoff rather than enforcing caller deadlines.
- **PY-COLAB-003 (High)**: `list_sessions()` (`L233-L239`) parses Rich Unicode table borders (`╭`, `┃`, `─`) as active session names.
- **PY-COLAB-004 (High)**: `create_session()` (`L267-L268`) defaults to `"default"` if no session name is passed instead of capturing the generated ID from `colab new` stdout; meanwhile `external_adapter.py:283-297` bypasses `GoogleColabCliAdapter` by instantiating legacy `ColabAdapter`.
- **PY-COLAB-005 (Medium)**: Overbroad `"auth"` substring matching in CLI error classification (`L175`) and unredacted exception output on CLI version failure (`L123-L125`).
