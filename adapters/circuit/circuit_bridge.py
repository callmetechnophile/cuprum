"""External adapter linking CIRCUIT (callmetechnophile/circuit) & Google ADK to Cuprum.

Design invariants:
- Keeps all tool execution, container isolation, and policy enforcement in Cuprum's Rust core.
- Uses strictly disjoint Redis namespaces (`cuprum:circuit:*`, `cuprum:agent:*`, `cuprum:sim:*`),
  never mutating CIRCUIT's `circuit:awareness:*` keys.
- Bounds autonomous design loops via `max_iterations` and deterministic SHA-256 cache keys.
- Submits privileged/resource-heavy actions as tracked Admin Panel service requests.
"""

from __future__ import annotations

import hashlib
import json
import re
from dataclasses import dataclass, field
from typing import Any, Callable

_SECRET_PATTERN = re.compile(r"(?i)(bearer\s+[A-Za-z0-9._\-]{8,}|api[_-]?key[\"']?\s*[:=]\s*[\"']?[^\"'\s,}]+)")
_SAFE_SEGMENT = re.compile(r"^[A-Za-z0-9._\-]+$")


def redact_secrets(text: str) -> str:
    """Redact tokens or API keys before storing handoff payloads or logs."""
    return _SECRET_PATTERN.sub("[REDACTED]", text)


def _validate_segment(value: str, label: str) -> str:
    cleaned = value.strip()
    if not cleaned or ".." in cleaned or not _SAFE_SEGMENT.match(cleaned):
        raise ValueError(f"invalid {label}: {value!r}")
    return cleaned


def cuprum_circuit_key(project_id: str, key: str) -> str:
    """Return a Cuprum-owned Redis key disjoint from `circuit:awareness:*`."""
    return f"cuprum:circuit:{_validate_segment(project_id, 'project_id')}:{_validate_segment(key, 'key')}"


def cuprum_agent_key(run_id: str, key: str) -> str:
    """Return a Cuprum-owned Redis key for Google ADK / autonomous loop state."""
    return f"cuprum:agent:{_validate_segment(run_id, 'run_id')}:{_validate_segment(key, 'key')}"


def simulation_cache_key(
    tool_id: str,
    tool_version: str,
    image_digest: str,
    inputs: dict[str, Any],
    flags: dict[str, Any] | list[str] | None = None,
) -> str:
    """Compute a deterministic `cuprum:sim:<sha256>` cache key for loop short-circuiting.

    Accepts canonical dict flags (matching CIRCUIT's `compute_sim_cache_key`) as well as
    legacy list flags. Empty/omitted flags normalize to `{}`.
    """
    canonical = json.dumps(
        {
            "flags": flags if flags is not None else {},
            "image_digest": image_digest.strip().lower(),
            "inputs": inputs,
            "tool_id": tool_id.strip().lower(),
            "tool_version": tool_version.strip(),
        },
        sort_keys=True,
        separators=(",", ":"),
        default=str,
    ).encode("utf-8")
    digest = hashlib.sha256(canonical).hexdigest()
    return f"cuprum:sim:{digest}"


@dataclass(frozen=True)
class ServiceRequestPayload:
    """Payload posted to Cuprum Admin Panel (`POST /api/admin/requests`)."""

    requester: str
    tool_id: str
    action: str
    project_id: str | None = None
    source: str = "circuit"
    requested_resources_json: str = "{}"
    reason: str | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "source": self.source,
            "requester": self.requester,
            "project_id": self.project_id,
            "tool_id": self.tool_id,
            "action": self.action,
            "requested_resources_json": self.requested_resources_json,
            "reason": redact_secrets(self.reason) if self.reason else None,
        }


@dataclass
class LoopRunResult:
    """Summary returned by a bounded Google ADK / CIRCUIT autonomous tool loop."""

    status: str  # "COMPLETE" | "MAX_ITERATIONS" | "FAILED"
    iterations: int
    cache_hits: int
    outputs: list[dict[str, Any]] = field(default_factory=list)
    error: str | None = None


def run_bounded_tool_loop(
    steps: list[dict[str, Any]],
    execute_fn: Callable[[dict[str, Any]], dict[str, Any]],
    *,
    cache_get: Callable[[str], dict[str, Any] | None] | None = None,
    cache_put: Callable[[str, dict[str, Any]], None] | None = None,
    max_iterations: int = 10,
) -> LoopRunResult:
    """Execute a bounded autonomous tool sequence with deterministic cache short-circuiting.

    Each step dict must supply `tool_id`, `tool_version`, `image_digest`, `inputs`, and
    optionally `flags`.
    """
    if max_iterations < 1:
        raise ValueError("max_iterations must be >= 1")

    outputs: list[dict[str, Any]] = []
    cache_hits = 0
    iterations = 0

    for step in steps:
        if iterations >= max_iterations:
            return LoopRunResult(
                status="MAX_ITERATIONS",
                iterations=iterations,
                cache_hits=cache_hits,
                outputs=outputs,
            )
        iterations += 1
        c_key = simulation_cache_key(
            tool_id=step["tool_id"],
            tool_version=step["tool_version"],
            image_digest=step["image_digest"],
            inputs=step.get("inputs", {}),
            flags=step.get("flags"),
        )
        if cache_get is not None:
            cached = cache_get(c_key)
            if cached is not None:
                cache_hits += 1
                outputs.append({"cache_key": c_key, "cache_hit": True, "result": cached})
                continue
        try:
            result = execute_fn(step)
        except Exception as exc:  # noqa: BLE001
            return LoopRunResult(
                status="FAILED",
                iterations=iterations,
                cache_hits=cache_hits,
                outputs=outputs,
                error=redact_secrets(str(exc)),
            )
        if cache_put is not None:
            cache_put(c_key, result)
        outputs.append({"cache_key": c_key, "cache_hit": False, "result": result})

    return LoopRunResult(
        status="COMPLETE",
        iterations=iterations,
        cache_hits=cache_hits,
        outputs=outputs,
    )
