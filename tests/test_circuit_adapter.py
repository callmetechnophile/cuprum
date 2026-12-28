from pathlib import Path
import sys

REPO_ROOT = Path(__file__).resolve().parents[1]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from adapters.circuit.circuit_bridge import (  # noqa: E402
    ServiceRequestPayload,
    cuprum_agent_key,
    cuprum_circuit_key,
    redact_secrets,
    run_bounded_tool_loop,
    simulation_cache_key,
)
import pytest  # noqa: E402


def test_disjoint_namespaces_and_deterministic_sim_key() -> None:
    assert cuprum_circuit_key("proj-1", "handoff") == "cuprum:circuit:proj-1:handoff"
    assert cuprum_agent_key("run-9", "lease") == "cuprum:agent:run-9:lease"
    with pytest.raises(ValueError):
        cuprum_circuit_key("bad:key", "x")
    with pytest.raises(ValueError):
        cuprum_agent_key("../escape", "x")

    k1 = simulation_cache_key("verilator", "5.034", "sha256:aaa", {"b": 2, "a": 1}, ["--lint-only"])
    k2 = simulation_cache_key("verilator", "5.034", "sha256:aaa", {"a": 1, "b": 2}, ["--lint-only"])
    assert k1 == k2
    assert k1.startswith("cuprum:sim:")

    # Parity with CIRCUIT's compute_sim_cache_key when flags is dict or omitted
    kd1 = simulation_cache_key("DEVSIM", "2.6", "sha256:AAA", {"v": 1}, {"mesh": "fine"})
    kd2 = simulation_cache_key("devsim", "2.6", "sha256:aaa", {"v": 1}, {"mesh": "fine"})
    assert kd1 == kd2
    assert simulation_cache_key("devsim", "2.6", "sha256:aaa", {"v": 1}) == simulation_cache_key(
        "devsim", "2.6", "sha256:aaa", {"v": 1}, {}
    )


def test_bounded_loop_caches_hits_and_enforces_max_iterations() -> None:
    store: dict[str, dict] = {}
    calls = 0

    def exec_step(step: dict) -> dict:
        nonlocal calls
        calls += 1
        return {"ok": True, "tool": step["tool_id"]}

    step = {
        "tool_id": "ngspice",
        "tool_version": "44",
        "image_digest": "sha256:bbb",
        "inputs": {"netlist": "rc.sp"},
    }
    res = run_bounded_tool_loop(
        [step, step],
        exec_step,
        cache_get=store.get,
        cache_put=lambda k, v: store.__setitem__(k, v),
        max_iterations=5,
    )
    assert res.status == "COMPLETE"
    assert res.iterations == 2
    assert res.cache_hits == 1
    assert calls == 1

    capped = run_bounded_tool_loop([step, step, step], exec_step, max_iterations=2)
    assert capped.status == "MAX_ITERATIONS"
    assert capped.iterations == 2


def test_secret_redaction_in_service_requests() -> None:
    payload = ServiceRequestPayload(
        requester="adk-worker",
        tool_id="yosys",
        action="synth",
        reason="Authorization: Bearer supersecretvalue1234",
    ).to_dict()
    assert "supersecretvalue1234" not in (payload["reason"] or "")
    assert "[REDACTED]" in redact_secrets("api_key=abcdef123456")
