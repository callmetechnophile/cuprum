# Agent 3 Audit Report: Python Integration (`interfaces/python` & `adapters`)

## 1. Python Inventory
- `interfaces/python/cuprum_api/`: `__init__.py`, `authentication.py` (718 lines), `colab_adapter.py` (47 lines), `drive_adapter.py` (1187 lines), `ipc.py` (187 lines), `serialization.py` (104 lines), plus stale `.pyc` bytecode artifacts in `__pycache__/` for removed local-system modules (`client`, `diagnostics`, `job_client`, `registry_client`, `router_client`, `storage_client`, `sync_db`, `workspace`).
- `adapters/`: `external_adapter.py` (396 lines), `google-colab/colab_cli_adapter.py` (402 lines), `google-drive/google_drive_v3.py` (779 lines), and broken residual `adapters/podman/__init__.py` importing deleted `.podman_adapter`.

## 2. Boundary Compliance Findings
- **PY-BND-001 (HIGH)**: Broken residual `adapters/podman/__init__.py:3-8` raises `ModuleNotFoundError` (`podman_adapter` deleted, `.pyc` orphaned).
- **PY-BND-002 (MEDIUM)**: `DriveAdapter` (`drive_adapter.py:365-444, 710-743, 846, 918, 1051-1053, 1140-1187`) retains local JSON/YAML state snapshots, direct file writes (`.remote_conflict.*`), and `BackgroundDriveSync` daemon thread loop.
- **PY-BND-003 (LOW)**: `colab_cli_adapter.py:276-292` retains unexposed `build_bootstrap_script` and `__pycache__` holds stale local module bytecode.

## 3. Google OAuth Findings
- **PY-OAUTH-001 (CRITICAL)**: `adapters/external_adapter.py:171` calls `flow.refresh_access_token(tok.refresh_token, existing=tok)`, causing `TypeError` against `authentication.py:436` signature `(self, bundle: OAuthTokenBundle)`.
- **PY-OAUTH-002 (CRITICAL)**: `FileCredentialStore.save_token` (`authentication.py:538-545`) writes plaintext JSON tokens; `_default_credential_store` (`external_adapter.py:76-82`) enables `allow_linux_file_fallback=True` under `/mnt/d/Electronics/secrets/tokens` where WSL2 drvFs exposes `0777` mode; `.token.json` and `.dpapi.bin` are mutually unreadable across Linux vs Windows/WSL2.
- **PY-OAUTH-003 (CRITICAL)**: `external_adapter.py:144-157` (`build_auth_url`) discards PKCE `code_verifier` and `state` and binds port `0`.
- **PY-OAUTH-004 (HIGH)**: `_CallbackHandler.do_GET` (`authentication.py:348-362`) sets `done.set()` on the first GET request regardless of path (e.g. `/favicon.ico`), breaking browser flow with `OAuthStateMismatchError`.
- **PY-OAUTH-005 (MEDIUM)**: `OAuth2ClientConfig.from_installed_json` (`authentication.py:121`) accepts `"web"` clients; `from_env` (`L154-155`) ignores env-suffixed Picker API keys; `is_expired` (`L223-227`) has zero skew margin; `post_form` omits `TimeoutError`/`socket.timeout`; `redact_sensitive_text` (`L57-61`) misses unlabelled `ya29.*`, `1//*`, `GOCSPX-*`, `AIza*`, and `code=` / `code_verifier=`.

## 4. Google Drive v3 Backend Findings
- **PY-DRV-001 (CRITICAL)**: `external_adapter.py:191` instantiates stateless `DriveAdapter` (`config_path=None`, `oauth_flow=None`, `initial_entries=None`); `sync_bidirectional` (`L250-264`) always raises `DriveFolderNotFoundError` at `drive_adapter.py:753`, Picker grant is unexposed in `PERMITTED_OPERATIONS["google_drive"]`, and `allow_public_link=True` bypasses Picker grant check.
- **PY-DRV-002 (HIGH)**: `google_drive_v3.py:269-316` (`update_existing_file`) performs non-atomic two-step `PATCH` (media then `appProperties`).
- **PY-DRV-003 (HIGH)**: `google_drive_v3.py:310, 363` returns caller-supplied `sha256` instead of server `sha256Checksum`, nullifying upload corruption check at `drive_adapter.py:826`.
- **PY-DRV-004 (HIGH)**: `LocalGooglePickerFlow` (`google_drive_v3.py:478-502`) serves HTML embedding `ACCESS_TOKEN` to any GET request on `127.0.0.1:{port}`, reads POST without max length before validating `csrf_state`, and binds IPv4 `127.0.0.1` while opening `http://localhost:{port}`.
- **PY-DRV-005 (MEDIUM)**: Sync edge cases: `drive_adapter.py:807` updates trashed `drive_file_id` instead of re-creating, `L963-965` drops duplicate remote names, `L969` `iterdir()` is non-recursive, `L1051` 1s timestamp conflict name collision, and `permissions` query under `drive.file` for non-owners returns empty causing `anyone_with_link_editor` to evaluate `False`.

## 5. Google Colab Adapter Findings (Verified Against Live `google-colab-cli 0.8.1`)
- **PY-COLAB-001 (CRITICAL)**: `colab_cli_adapter.py:142-160` regex `\bauth\b` falsely matches `--auth` in `colab --help`, causing `authenticate()` (`L195-202`) to run non-existent subcommand `colab auth --auth oauth2`.
- **PY-COLAB-002 (HIGH)**: `execute_script` (`L303-310`) omits `--timeout <sec>` on `colab exec` (defaults to CLI 30s idle cutoff instead of honoring caller timeout).
- **PY-COLAB-003 (HIGH)**: `list_sessions()` (`L233-239`) misparses Rich Unicode box-drawing borders (`╭`, `┃`) as session names.
- **PY-COLAB-004 (HIGH)**: `create_session()` (`L267-268`) fabricates `"default"` when session name omitted instead of parsing `colab new` stdout; `external_adapter.py:283-297` bypasses `GoogleColabCliAdapter` via `ColabAdapter`.
- **PY-COLAB-005 (MEDIUM)**: Overbroad `"auth"` substring error classification (`L175`) and unredacted version error output (`L123-125`).
