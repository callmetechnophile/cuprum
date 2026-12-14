"""Security and schema compliance suite for Cuprum's local web registration & encrypted admin.json."""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

import jsonschema
import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters"))

from cuprum_api.drive_adapter import DrivePolicyError, validate_admin_config_no_secrets  # noqa: E402


def _sample_valid_admin_json() -> dict[str, object]:
    return {
        "schema_version": "1.0.0",
        "application": {"name": "Cuprum", "configuration_type": "user_profile"},
        "profile": {
            "user_id": "11111111-2222-4333-8444-555555555555",
            "full_name": "Ada Lovelace",
            "username": "ada_lovelace",
            "email": "ada@example.com",
            "date_of_birth": None,
            "profile_logo": "assets/profile/logo.png",
        },
        "appearance": {"theme": "dark-technical", "accent": "copper"},
        "authentication": {
            "provider": "google",
            "provider_subject": "google-sub-123456",
            "account_email": "ada@example.com",
            "authentication_status": "verified",
        },
        "google": {
            "oauth_client_id": "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com",
            "drive_api_enabled": True,
            "picker_api_enabled": True,
            "picker_project_number": "783686068776",
            "picker_api_key_reference": "cuprum-mk-20261214-abcdef",
            "encrypted_picker_api_key": {
                "encryption_schema_version": "1.0.0",
                "algorithm": "AES-256-GCM",
                "key_reference": "cuprum-mk-20261214-abcdef",
                "nonce": "AAAAAAAAAAAAAAAA",
                "ciphertext": "QkJCQkJCQkJCQkJC",
                "tag": "Q0NDQ0NDQ0NDQ0NDQ0NDQw==",
            },
            "encrypted_google_api_key": None,
            "drive_folder": {
                "folder_id": "1CuprumUserFolder01",
                "folder_name": "Cuprum",
                "folder_url": "https://drive.google.com/drive/folders/1CuprumUserFolder01",
                "permissions": {
                    "can_read": True,
                    "can_create": True,
                    "can_update": True,
                    "can_delete": False,
                },
            },
        },
        "third_party_credentials": {},
        "storage": {
            "local_configuration": True,
            "local_config_path": None,
            "drive_synchronization": True,
            "synchronize_date_of_birth": False,
            "synchronize_profile_logo": True,
            "sync_status": "synced",
            "last_sync_at": "2026-12-14T12:00:00Z",
            "drive_file_id": "drive_admin_001",
            "drive_file_sha256": "a" * 64,
            "last_sync_error": None,
        },
        "registration": {
            "completed": True,
            "created_at": "2026-12-14T11:55:00Z",
            "last_updated": "2026-12-14T12:00:00Z",
        },
    }


def test_admin_schema_draft_2020_12_and_strict_additional_properties() -> None:
    schema_path = ROOT_DIR / "registry" / "schema" / "admin.schema.json"
    schema = json.loads(schema_path.read_text(encoding="utf-8"))
    jsonschema.Draft202012Validator.check_schema(schema)
    validator = jsonschema.Draft202012Validator(schema)

    sample = _sample_valid_admin_json()
    validator.validate(sample)

    # Extra unapproved secret properties must fail schema validation
    forged = json.loads(json.dumps(sample))
    forged["authentication"]["access_token"] = "ya29.forbidden"
    with pytest.raises(jsonschema.ValidationError):
        validator.validate(forged)

    forged_key = json.loads(json.dumps(sample))
    forged_key["google"]["picker_api_key"] = "AIzaSyPlaintextForbidden"
    with pytest.raises(jsonschema.ValidationError):
        validator.validate(forged_key)

    # Inline Base64 profile image must fail schema validation
    forged_logo = json.loads(json.dumps(sample))
    forged_logo["profile"]["profile_logo"] = "data:image/png;base64,AAAA"
    with pytest.raises(jsonschema.ValidationError):
        validator.validate(forged_logo)


def test_admin_drive_upload_policy_blocks_tokens_keys_and_unconsented_pii() -> None:
    safe = _sample_valid_admin_json()
    validate_admin_config_no_secrets(safe)

    for bad_key, bad_val in [
        ("access_token", "ya29.secret"),
        ("refresh_token", "1//secret"),
        ("client_secret", "GOCSPX-secret"),
        ("master_key", "deadbeef"),
        ("local_config_path", "C:\\Users\\alice\\AppData\\Local\\Cuprum\\config\\admin.json"),
    ]:
        forged = json.loads(json.dumps(safe))
        forged["storage" if bad_key == "local_config_path" else "authentication"][bad_key] = bad_val
        with pytest.raises(DrivePolicyError):
            validate_admin_config_no_secrets(forged)

    # Unconsented DOB and logo must be blocked pre-upload
    forged_dob = json.loads(json.dumps(safe))
    forged_dob["profile"]["date_of_birth"] = "1995-01-15"
    with pytest.raises(DrivePolicyError, match="date_of_birth"):
        validate_admin_config_no_secrets(forged_dob)

    forged_logo = json.loads(json.dumps(safe))
    forged_logo["storage"]["synchronize_profile_logo"] = False
    with pytest.raises(DrivePolicyError, match="profile_logo"):
        validate_admin_config_no_secrets(forged_logo)


def test_registration_ui_assets_enforce_branding_privacy_and_zero_tracking() -> None:
    assets_dir = ROOT_DIR / "core" / "rust" / "crates" / "registration-server" / "assets"
    html = (assets_dir / "index.html").read_text(encoding="utf-8")
    js = (assets_dir / "app.js").read_text(encoding="utf-8")

    assert "CUPRUM" in html
    assert "ALL YOUR DATA WILL BE STORED IN YOUR DEVICE AND DRIVE ONLY" in html
    assert "google_oauth" not in html.lower() or "oauth_client_id" in html
    # Zero inline <script> or external analytics/tracking domains
    assert not re.search(r"<script(?![^>]*\bsrc=['\"]/app\.js['\"])", html, re.IGNORECASE)
    for tracker in ("googletagmanager", "google-analytics", "segment.com", "mixpanel", "amplitude", "sentry.io"):
        assert tracker not in html.lower()
        assert tracker not in js.lower()
    # Separated Google configuration fields & explicit DOB explanation
    for field_id in ("oauth_client_id", "picker_project_number", "picker_api_key", "google_api_key", "drive_api_enabled", "picker_api_enabled"):
        assert f'id="{field_id}"' in html
    assert "X-Cuprum-CSRF" in js


def test_registration_server_source_contains_security_controls_and_exact_port() -> None:
    reg_src = (ROOT_DIR / "core" / "rust" / "crates" / "registration-server" / "src" / "lib.rs").read_text(
        encoding="utf-8"
    )
    sec_src = (ROOT_DIR / "core" / "rust" / "crates" / "registration-server" / "src" / "security.rs").read_text(
        encoding="utf-8"
    )
    assert 'pub const DEFAULT_REGISTRATION_HOST: &str = "127.0.0.1";' in reg_src
    assert "pub const DEFAULT_REGISTRATION_PORT: u16 = 5204;" in reg_src
    assert "NonLoopbackHostRejected" in reg_src
    assert "PortConflict" in reg_src
    assert "constant_time_eq" in sec_src
    assert "X-Frame-Options" in sec_src
    assert "Content-Security-Policy" in sec_src
