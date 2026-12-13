"""Versioned JSON serialization, schema validation, and SHA-256 helpers."""

from __future__ import annotations

import hashlib
import json
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import yaml
from jsonschema import Draft202012Validator

PROTOCOL_VERSION = "1.0"


class CuprumSerializationError(ValueError):
    """Raised when IPC payloads or manifest files fail validation."""


@dataclass(slots=True)
class IpcRequest:
    operation: str
    payload: dict[str, Any] = field(default_factory=dict)
    protocol_version: str = PROTOCOL_VERSION
    request_id: str = field(default_factory=lambda: str(uuid.uuid4()))

    def to_json_line(self) -> str:
        if not self.request_id.strip():
            raise CuprumSerializationError("request_id must not be empty")
        return json.dumps(
            {
                "protocol_version": self.protocol_version,
                "request_id": self.request_id,
                "operation": self.operation,
                "payload": self.payload,
            },
            separators=(",", ":"),
        )


@dataclass(slots=True)
class IpcResponse:
    protocol_version: str
    request_id: str
    status: str
    data: Any = None
    error: dict[str, str] | None = None

    @classmethod
    def from_json_line(cls, raw: str) -> IpcResponse:
        try:
            obj = json.loads(raw)
        except json.JSONDecodeError as exc:
            raise CuprumSerializationError(f"Invalid IPC JSON response: {exc}") from exc

        if obj.get("protocol_version") != PROTOCOL_VERSION:
            raise CuprumSerializationError(
                f"Incompatible IPC protocol_version: {obj.get('protocol_version')!r}"
            )
        return cls(
            protocol_version=obj["protocol_version"],
            request_id=obj.get("request_id", ""),
            status=obj.get("status", "error"),
            data=obj.get("data"),
            error=obj.get("error"),
        )


def compute_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def load_json_file(path: Path) -> Any:
    with path.open("r", encoding="utf-8") as handle:
        return json.load(handle)


def dump_json_file(data: Any, path: Path) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8") as handle:
        json.dump(data, handle, indent=2)
        handle.write("\n")
    return path


def load_yaml_file(path: Path) -> Any:
    with path.open("r", encoding="utf-8") as handle:
        return yaml.safe_load(handle)


def validate_against_schema(data: Any, schema_path: Path) -> list[str]:
    schema = load_json_file(schema_path)
    validator = Draft202012Validator(schema)
    errors = []
    for err in sorted(validator.iter_errors(data), key=lambda e: list(e.path)):
        loc = ".".join(str(p) for p in err.path) or "<root>"
        errors.append(f"{loc}: {err.message}")
    return errors
