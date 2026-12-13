"""Interactive compute routing confirmation workflow backed by Rust execution-policy."""

from __future__ import annotations

from typing import Any, Callable

from .ipc import IpcTransportError
from .job_client import JobClient


class RoutingAbortedError(RuntimeError):
    """Raised when the user cancels or declines execution confirmation."""


def format_routing_prompt(decision: dict[str, Any]) -> str:
    lines = [
        f"Recommended: {decision.get('recommended_environment')} "
        f"({decision.get('recommendation_reason')})",
        decision.get("prompt", "Where do you want to run this simulation?"),
    ]
    for opt in decision.get("options", []):
        status = "compatible" if opt.get("compatible") else "incompatible"
        lines.append(f"  - {opt.get('environment')} [{status}]: {opt.get('reason')}")
    return "\n".join(lines)


class ComputeRouterClient:
    """Enforces explicit user confirmation before scheduling execution via Rust."""

    def __init__(self, jobs: JobClient) -> None:
        self._jobs = jobs

    def route_with_confirmation(
        self,
        tool_id: str,
        *,
        prompt_fn: Callable[[dict[str, Any]], str],
        input_file_size_mb: float | None = None,
        mesh_elements: int | None = None,
        gpu_requested: bool = False,
        hybrid_supported: bool = False,
        max_attempts: int = 10,
    ) -> dict[str, Any]:
        analysis = self._jobs.analyze_workload(
            tool_id,
            input_file_size_mb=input_file_size_mb,
            mesh_elements=mesh_elements,
            gpu_requested=gpu_requested,
            hybrid_supported=hybrid_supported,
        )
        decision = analysis["routing"]
        job_id = decision["job_id"]

        for _ in range(max_attempts):
            selected = prompt_fn(decision).strip().lower()
            if selected in {"", "cancel", "abort", "quit", "n", "no"}:
                raise RoutingAbortedError(f"Execution cancelled before start for job {job_id}.")

            matched = next(
                (o for o in decision.get("options", []) if o.get("environment") == selected),
                None,
            )
            if matched is None:
                # Re-prompt on unknown selection; never silently guess
                decision = {
                    **decision,
                    "prompt": f"Unknown environment '{selected}'. Where do you want to run this simulation?",
                }
                continue
            if not matched.get("compatible", False):
                # Reject incompatible selection and ask user to choose another supported environment
                decision = {
                    **decision,
                    "prompt": (
                        f"Selected environment '{selected}' is incompatible ({matched.get('reason')}). "
                        "Select another supported environment or 'cancel':"
                    ),
                }
                continue

            try:
                scheduled = self._jobs.confirm_execution(
                    job_id,
                    selected,
                    confirmed_by_user=True,
                )
            except IpcTransportError as exc:
                if exc.code == "POLICY_REJECTED":
                    decision = {**decision, "prompt": f"Policy rejected selection ({exc}). Choose another:"}
                    continue
                raise

            return {
                "analysis": analysis,
                "scheduled_job": scheduled,
            }

        raise RoutingAbortedError(
            f"Exceeded {max_attempts} confirmation attempts without a compatible selection for job {job_id}."
        )
