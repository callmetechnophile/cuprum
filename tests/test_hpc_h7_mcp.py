from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import uuid

REPO_ROOT = Path(__file__).resolve().parents[1]
REGISTRY_JSON = REPO_ROOT / "registry" / "data" / "electronics-tools.json"


def _resolve_bin(name: str) -> Path:
    candidates: list[Path] = []
    if target_dir := os.environ.get("CARGO_TARGET_DIR"):
        candidates.append(Path(target_dir) / "debug" / name)
    if on_path := shutil.which(name):
        candidates.append(Path(on_path))
    candidates.append(REPO_ROOT / "core" / "rust" / "target" / "debug" / name)
    candidates.append(Path(f"/mnt/d/Packages/target-linux/debug/{name}"))
    for cand in candidates:
        if cand.exists():
            return cand
    raise AssertionError(f"missing built binary `{name}`; checked {[str(c) for c in candidates]}")


def _seed_mcp_db(db_path: Path, *, scope: str) -> tuple[str, str]:
    cuprum_bin = _resolve_bin("cuprum")
    # Initialize accounting/controller tables via read-only CLI call first
    subprocess.run(
        [str(cuprum_bin), "hpc", "accounting", "--db", str(db_path), "--json"],
        check=True,
        capture_output=True,
        text=True,
    )
    cluster_id = str(uuid.uuid4())
    client_id = str(uuid.uuid4())
    node_id = str(uuid.uuid4())

    conn = sqlite3.connect(db_path)
    conn.execute("PRAGMA foreign_keys = ON")
    conn.executescript(
        """
        CREATE TABLE IF NOT EXISTS clusters (
            cluster_id TEXT PRIMARY KEY,
            cluster_name TEXT NOT NULL,
            ca_fingerprint_sha256 TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS nodes (
            node_id TEXT PRIMARY KEY,
            cluster_id TEXT NOT NULL REFERENCES clusters(cluster_id),
            hostname TEXT NOT NULL UNIQUE,
            role TEXT NOT NULL,
            allocatable INTEGER NOT NULL DEFAULT 0,
            health TEXT NOT NULL DEFAULT 'unknown',
            last_heartbeat_at TEXT,
            boot_id TEXT,
            last_sequence_number INTEGER NOT NULL DEFAULT 0,
            capability_generation INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS mcp_clients (
            client_id TEXT PRIMARY KEY,
            actor TEXT NOT NULL,
            scope TEXT NOT NULL,
            allowed_clusters_json TEXT NOT NULL,
            revoked_at TEXT,
            revocation_reason TEXT,
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS mcp_quotas (
            actor TEXT PRIMARY KEY,
            max_cpu_cores INTEGER NOT NULL,
            max_memory_bytes INTEGER NOT NULL,
            max_gpu_count INTEGER NOT NULL,
            max_concurrent_jobs INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS mcp_approvals (
            approval_id TEXT PRIMARY KEY,
            actor TEXT NOT NULL,
            operation TEXT NOT NULL,
            target_id TEXT NOT NULL,
            approved_by TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            consumed_at TEXT
        );
        """
    )
    conn.execute(
        "INSERT INTO clusters VALUES (?, 'hpc-ci-cluster', ?, '2026-12-21T16:00:00Z')",
        (cluster_id, "sha256:" + ("d" * 64)),
    )
    conn.execute(
        "INSERT INTO nodes VALUES (?, ?, 'exec-ci-01', 'execution', 1, 'healthy', '2099-01-01T00:00:00Z', ?, 1, 1)",
        (node_id, cluster_id, str(uuid.uuid4())),
    )
    conn.execute(
        "INSERT INTO mcp_clients VALUES (?, 'engineer01', ?, ?, NULL, NULL, '2026-12-21T16:00:00Z')",
        (client_id, scope, json.dumps([cluster_id])),
    )
    conn.execute(
        "INSERT INTO mcp_quotas VALUES ('engineer01', 8, 17179869184, 1, 2)"
    )
    conn.execute(
        "INSERT INTO mcp_approvals VALUES ('apr-py-01', 'engineer01', 'submit_workload', 'py-idem-0001', 'admin01', '2099-01-01T00:00:00Z', NULL)"
    )
    conn.commit()
    conn.close()
    return cluster_id, client_id


def _run_newline_client(cmd: list[str], requests: list[dict]) -> list[dict]:
    """Independent MCP Client A: newline-delimited JSON-RPC 2.0 over stdio."""
    payload = "".join(json.dumps(r) + "\n" for r in requests).encode("utf-8")
    proc = subprocess.run(cmd, input=payload, capture_output=True, check=True)
    lines = [ln for ln in proc.stdout.decode("utf-8").splitlines() if ln.strip()]
    return [json.loads(ln) for ln in lines]


def _run_content_length_client(cmd: list[str], requests: list[dict]) -> list[dict]:
    """Independent MCP Client B: Content-Length LSP-framed JSON-RPC 2.0 over stdio."""
    chunks = bytearray()
    for req in requests:
        body = json.dumps(req).encode("utf-8")
        chunks.extend(f"Content-Length: {len(body)}\r\n\r\n".encode("ascii"))
        chunks.extend(body)
    proc = subprocess.run(cmd, input=bytes(chunks), capture_output=True, check=True)
    raw = proc.stdout
    out: list[dict] = []
    idx = 0
    while idx < len(raw):
        hdr_end = raw.find(b"\r\n\r\n", idx)
        assert hdr_end != -1, f"malformed Content-Length frame in {raw[idx:]!r}"
        header = raw[idx:hdr_end].decode("ascii")
        length = int(header.split(":")[1].strip())
        body_start = hdr_end + 4
        body_end = body_start + length
        out.append(json.loads(raw[body_start:body_end].decode("utf-8")))
        idx = body_end
    return out


def test_h7_two_independent_mcp_clients_read_only_and_adversarial(tmp_path: Path) -> None:
    mcp_bin = _resolve_bin("cuprum_mcp")
    db_path = tmp_path / "controller_h7_ro.db"
    cluster_id, client_id = _seed_mcp_db(db_path, scope="read_only")

    cmd = [
        str(mcp_bin),
        "--db",
        str(db_path),
        "--cluster-id",
        cluster_id,
        "--client-id",
        client_id,
        "--registry",
        str(REGISTRY_JSON),
        "--mock-openpbs",
    ]
    requests = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
        {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "list_clusters", "arguments": {}}},
        {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "search_engineering_tools", "arguments": {"query": "yosys"}}},
        {
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "submit_workload",
                "arguments": {
                    "cluster_id": cluster_id,
                    "tool_id": "yosys",
                    "image_digest": "sha256:" + ("a" * 64),
                    "cpu_cores": 2,
                    "memory_bytes": 1048576,
                    "idempotency_key": "py-idem-0001",
                    "approval_id": "apr-py-01",
                },
            },
        },
        {"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "bash", "arguments": {}}},
    ]

    for resp_list in (
        _run_newline_client(cmd, requests),
        _run_content_length_client(cmd, requests),
    ):
        assert len(resp_list) == 6
        assert resp_list[0]["result"]["serverInfo"]["name"] == "cuprum-hpc-mcp"
        assert len(resp_list[1]["result"]["tools"]) >= 15
        clusters_body = json.loads(resp_list[2]["result"]["content"][0]["text"])
        assert clusters_body["clusters"][0]["cluster_id"] == cluster_id
        search_body = json.loads(resp_list[3]["result"]["content"][0]["text"])
        assert any(t["tool_id"] == "yosys" for t in search_body["tools"])
        # Read-only caller rejected on submit_workload, and raw bash rejected
        assert resp_list[4]["error"]["code"] == -32003
        assert resp_list[5]["error"]["code"] == -32601


def test_h7_authorized_submit_and_adversarial_policy_via_cuprum_cli(tmp_path: Path) -> None:
    cuprum_bin = _resolve_bin("cuprum")
    db_path = tmp_path / "controller_h7_sub.db"
    cluster_id, client_id = _seed_mcp_db(db_path, scope="submit")

    cmd = [
        str(cuprum_bin),
        "hpc",
        "mcp",
        "--db",
        str(db_path),
        "--cluster-id",
        cluster_id,
        "--client-id",
        client_id,
        "--registry",
        str(REGISTRY_JSON),
        "--mock-openpbs",
    ]
    requests = [
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "submit_workload",
                "arguments": {
                    "cluster_id": cluster_id,
                    "tool_id": "verilator",
                    "image_digest": "sha256:" + ("b" * 64),
                    "cpu_cores": 2,
                    "memory_bytes": 2097152,
                    "idempotency_key": "py-idem-0001",
                    "approval_id": "apr-py-01",
                },
            },
        },
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "validate_workload_request",
                "arguments": {
                    "cluster_id": cluster_id,
                    "tool_id": "verilator",
                    "image_digest": "sha256:" + ("b" * 64),
                    "cpu_cores": 2,
                    "memory_bytes": 2097152,
                    "privileged": True,
                },
            },
        },
    ]
    resps = _run_newline_client(cmd, requests)
    sub_body = json.loads(resps[0]["result"]["content"][0]["text"])
    assert sub_body["pbs_job_id"] == "1.cuprum-lab"
    assert resps[1]["result"]["isError"] is True
    assert "privileged" in resps[1]["result"]["content"][0]["text"]
