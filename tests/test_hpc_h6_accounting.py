from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import uuid

import jsonschema

REPO_ROOT = Path(__file__).resolve().parents[1]
PERSISTENCE_SCHEMA = REPO_ROOT / "registry" / "schema" / "hpc" / "hpc-persistence-entities.schema.json"


def _resolve_cuprum_bin() -> Path:
    candidates: list[Path] = []
    if target_dir := os.environ.get("CARGO_TARGET_DIR"):
        candidates.append(Path(target_dir) / "debug" / "cuprum")
    if on_path := shutil.which("cuprum"):
        candidates.append(Path(on_path))
    candidates.append(REPO_ROOT / "core" / "rust" / "target" / "debug" / "cuprum")
    candidates.append(Path("/mnt/d/Packages/target-linux/debug/cuprum"))
    for cand in candidates:
        if cand.exists():
            return cand
    raise AssertionError(f"missing built cuprum binary; checked {[str(c) for c in candidates]}")


def test_h6_architecture_doc_exists() -> None:
    doc = REPO_ROOT / "docs" / "architecture" / "hpc-accounting-provenance.md"
    assert doc.exists(), f"missing H6 doc: {doc}"
    text = doc.read_text(encoding="utf-8")
    assert "Unknown" in text and "Stale" in text
    assert "requested" in text and "scheduler_allocated" in text and "observed_used" in text


def test_h6_cli_accounting_and_provenance_queries_work_on_real_sqlite(tmp_path: Path) -> None:
    cli_bin = _resolve_cuprum_bin()

    db_path = tmp_path / "controller_h6.db"
    cluster_id = str(uuid.uuid4())
    workload_id = str(uuid.uuid4())
    attempt_id = str(uuid.uuid4())
    prov_id = str(uuid.uuid4())
    node_id = str(uuid.uuid4())
    img_digest = "sha256:" + ("a" * 64)
    art_digest = "sha256:" + ("c" * 64)

    # First run read-only accounting query on empty/initialized DB
    res = subprocess.run(
        [str(cli_bin), "hpc", "accounting", "--db", str(db_path), "--json"],
        check=True,
        capture_output=True,
        text=True,
    )
    assert json.loads(res.stdout) == []

    # Populate provenance + unknown sample directly in the initialized SQLite DB
    conn = sqlite3.connect(db_path)
    conn.execute("PRAGMA foreign_keys = ON")
    conn.execute(
        """
        INSERT INTO hpc_workloads (
            workload_id, cluster_id, submitting_user, idempotency_key,
            tool_id, tool_version, image_digest, source_revision, requested_json, created_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        """,
        (
            workload_id,
            cluster_id,
            "engineer01",
            "h6-py-cli-test-001",
            "verilator",
            "5.028",
            img_digest,
            "git:1234abcd",
            json.dumps({"cpu_cores": 4, "memory_bytes": 4294967296, "gpu_count": 0}),
            "2026-12-21T14:00:00Z",
        ),
    )
    conn.execute(
        """
        INSERT INTO hpc_execution_attempts (
            attempt_id, workload_id, attempt_number, pbs_job_id,
            assigned_vnodes_json, node_id, exit_code, cleanup_executed, started_at, completed_at
        ) VALUES (?, ?, 1, '555.pbs', ?, ?, 0, 1, '2026-12-21T14:00:00Z', '2026-12-21T14:01:00Z')
        """,
        (attempt_id, workload_id, json.dumps(["node-01"]), node_id),
    )
    conn.execute(
        """
        INSERT INTO hpc_provenance_records (
            provenance_id, cluster_id, workload_id, attempt_id, attempt_number,
            submitting_user, pbs_job_id, assigned_vnodes_json, image_ref, image_digest,
            tool_id, tool_version, source_revision, artifact_sha256_json, exit_code, created_at
        ) VALUES (?, ?, ?, ?, 1, 'engineer01', '555.pbs', ?, 'ghcr.io/cuprum/sim@' || ?, ?, 'verilator', '5.028', 'git:1234abcd', ?, 0, '2026-12-21T14:01:00Z')
        """,
        (
            prov_id,
            cluster_id,
            workload_id,
            attempt_id,
            json.dumps(["node-01"]),
            img_digest,
            img_digest,
            json.dumps(
                [
                    {
                        "id": str(uuid.uuid4()),
                        "relative_path": "out/result.vcd",
                        "sha256": art_digest,
                        "size_bytes": 128,
                    }
                ]
            ),
        ),
    )
    conn.execute(
        """
        INSERT INTO hpc_resource_samples (
            sample_id, cluster_id, scope_kind, scope_id, metric_name,
            value, unit, source, quality, measured_at, inserted_seq
        ) VALUES (?, ?, 'node', ?, 'gpu_utilization_pct', NULL, 'percent', 'agent', 'unknown', '2026-12-21T14:01:00Z', 1)
        """,
        (str(uuid.uuid4()), cluster_id, node_id),
    )
    conn.commit()
    conn.close()

    prov_res = subprocess.run(
        [
            str(cli_bin),
            "hpc",
            "provenance",
            "--db",
            str(db_path),
            "--workload",
            workload_id,
            "--json",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    summary = json.loads(prov_res.stdout)
    assert summary["workload_id"] == workload_id
    assert len(summary["attempts"]) == 1
    assert summary["attempts"][0]["pbs_job_id"] == "555.pbs"
    assert summary["attempts"][0]["artifacts"][0]["sha256"] == art_digest

    # Verify unknown sample in Prometheus output does NOT coerce to 0
    prom_res = subprocess.run(
        [
            str(cli_bin),
            "hpc",
            "accounting",
            "--db",
            str(db_path),
            "--scope",
            node_id,
            "--prometheus",
            "--json",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    prom_payload = json.loads(prom_res.stdout)
    assert prom_payload["count"] == 1
    assert "cuprum_hpc_sample_unknown{" in prom_payload["prometheus_text"]
    assert " 1\n" in prom_payload["prometheus_text"]

    # Validate persistence envelope against H0 JSON Schema
    schema = json.loads(PERSISTENCE_SCHEMA.read_text(encoding="utf-8"))
    envelope = {
        "schema_version": "hpc.v1",
        "cluster_id": cluster_id,
        "entity_type": "provenance_record",
        "record": {
            "id": summary["attempts"][0]["id"],
            "workload_id": workload_id,
            "pbs_job_id": summary["attempts"][0]["pbs_job_id"],
            "image_digest": summary["attempts"][0]["image_digest"],
        },
    }
    jsonschema.validate(instance=envelope, schema=schema)
