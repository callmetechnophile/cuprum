"""Registry client communicating with the Rust core and caching manifests locally."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from .ipc import IpcTransport
from .serialization import (
    CuprumSerializationError,
    dump_json_file,
    load_json_file,
    validate_against_schema,
)


class RegistryClient:
    """Loads, caches, validates, queries, and exports the Cuprum tool registry."""

    def __init__(
        self,
        transport: IpcTransport,
        schema_path: Path | None = None,
        cache_dir: Path | None = None,
    ) -> None:
        self._transport = transport
        self._schema_path = schema_path
        self._cache_dir = cache_dir
        self._cached_registry: dict[str, Any] | None = None

    def load(self, force_refresh: bool = False) -> dict[str, Any]:
        if self._cached_registry is not None and not force_refresh:
            return self._cached_registry

        registry = self._transport.call("load_registry", {})
        if self._schema_path is not None and self._schema_path.exists():
            errors = validate_against_schema(registry, self._schema_path)
            if errors:
                raise CuprumSerializationError(f"Registry failed schema validation: {errors[:5]}")

        self._cached_registry = registry
        if self._cache_dir is not None:
            dump_json_file(registry, self._cache_dir / "electronics-tools.cache.json")
        return registry

    def unload(self) -> None:
        self._cached_registry = None

    def validate(self, registry_data: dict[str, Any]) -> list[str]:
        if self._schema_path is None:
            raise CuprumSerializationError("No schema_path configured for RegistryClient")
        return validate_against_schema(registry_data, self._schema_path)

    def get_category(self, category_id: str) -> dict[str, Any]:
        # Use cached local registry when loaded to avoid unnecessary calls.
        if self._cached_registry is not None:
            for cat in self._cached_registry.get("categories", []):
                if cat.get("category_id") == category_id:
                    return cat
        return self._transport.call("get_category", {"category_id": category_id})

    def get_tool(self, tool_id: str) -> dict[str, Any]:
        if self._cached_registry is not None:
            for cat in self._cached_registry.get("categories", []):
                for tool in cat.get("tools", []):
                    if tool.get("tool_id") == tool_id:
                        return tool
        return self._transport.call("get_tool", {"tool_id": tool_id})

    def update_tool_metadata(self, tool_id: str, updates: dict[str, Any]) -> dict[str, Any]:
        """Updates metadata in local cached manifest after schema validation."""
        registry = self.load()
        for cat in registry.get("categories", []):
            for idx, tool in enumerate(cat.get("tools", [])):
                if tool.get("tool_id") == tool_id:
                    updated = {**tool, **updates}
                    candidate = {
                        **registry,
                        "categories": [
                            (
                                {
                                    **c,
                                    "tools": [
                                        updated if i == idx else t
                                        for i, t in enumerate(c["tools"])
                                    ],
                                }
                                if c["category_id"] == cat["category_id"]
                                else c
                            )
                            for c in registry["categories"]
                        ],
                    }
                    if self._schema_path is not None and self._schema_path.exists():
                        errs = validate_against_schema(candidate, self._schema_path)
                        if errs:
                            raise CuprumSerializationError(f"Invalid tool update: {errs}")
                    self._cached_registry = candidate
                    return updated
        raise KeyError(f"Unknown tool_id: {tool_id}")

    def export_json(self, destination: str | Path) -> Path:
        dest_path = Path(destination)
        if self._cached_registry is not None:
            return dump_json_file(self._cached_registry, dest_path)
        result = self._transport.call("export_registry_json", {})
        if isinstance(result, dict) and "registry_json" in result:
            dest_path.parent.mkdir(parents=True, exist_ok=True)
            dest_path.write_text(result["registry_json"], encoding="utf-8")
            return dest_path
        return dump_json_file(result, dest_path)

    def import_json(self, source: str | Path) -> dict[str, Any]:
        data = load_json_file(Path(source))
        if self._schema_path is not None and self._schema_path.exists():
            errs = validate_against_schema(data, self._schema_path)
            if errs:
                raise CuprumSerializationError(f"Imported JSON failed schema validation: {errs[:5]}")
        self._cached_registry = data
        return data
