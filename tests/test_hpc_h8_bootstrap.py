from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import uuid

REPO_ROOT = Path(__file__).resolve().parents[1]
INSTALL_SH = REPO_ROOT / "distribution" / "linux" / "install.sh"
UNINSTALL_SH = REPO_ROOT / "distribution" / "linux" / "uninstall.sh"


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


def test_h8_installer_supports_deployment_profiles_and_preserves_workstation_default() -> None:
    install_txt = INSTALL_SH.read_text(encoding="utf-8")
    uninstall_txt = UNINSTALL_SH.read_text(encoding="utf-8")
    assert "--profile" in install_txt
    assert "workstation|hpc-client|hpc-controller|compute-node-agent" in install_txt
    assert "cuprum-controller.service" in uninstall_txt
    assert "cuprum-agent.service" in uninstall_txt


def test_h8_cli_bootstrap_multinode_lifecycle_over_real_binary(tmp_path: Path) -> None:
    cuprum_bin = _resolve_cuprum_bin()
    cluster_id = str(uuid.uuid4())
    ctrl_id = str(uuid.uuid4())
    exec_id = str(uuid.uuid4())

    manifest = {
        "schema_version": "hpc.v1",
        "cluster_id": cluster_id,
        "cluster_name": "py-h8-lab",
        "scheduler": {
            "type": "openpbs",
            "version": "23.06.06",
            "server_host": "pbs-ctrl",
            "authoritative": True,
        },
        "hosts": [
            {
                "node_id": ctrl_id,
                "hostname": "pbs-ctrl",
                "role": "control",
                "os_distro": "debian-13",
                "arch": "amd64",
                "package_source_policy": "pinned_distro_or_vendor",
            },
            {
                "node_id": exec_id,
                "hostname": "exec-01",
                "role": "execution",
                "os_distro": "debian-13",
                "arch": "amd64",
                "package_source_policy": "pinned_distro_or_vendor",
            },
        ],
        "queues": [{"name": "workq", "enabled": True, "started": True, "max_walltime_secs": 3600}],
        "vnodes": [{"name": "exec-01", "node_id": exec_id, "cpus": 4, "memory_mb": 8192, "gpus": 0}],
        "runtime": {
            "engine": "rootless_podman",
            "min_podman_version": "4.9.0",
            "require_user_namespaces": True,
            "allow_privileged": False,
            "storage_driver": "overlay",
        },
        "storage": {
            "controller_db_storage_type": "local_block",
            "shared_project_mount": "/shared/projects",
            "scratch_root": "/scratch/cuprum",
        },
        "network_policy": {
            "default_container_network": "none",
            "agent_transport": "grpc_mtls",
            "allowed_agent_ports": [7443],
        },
        "identity": {
            "submission_mode": "per_user",
            "identity_provider": "site_pam_nss",
            "mtls_ca_fingerprint_sha256": "sha256:" + ("e" * 64),
        },
    }
    hosts = [
        {
            "hostname": "pbs-ctrl",
            "os_distro": "debian-13",
            "arch": "amd64",
            "ssh_reachable": True,
            "openpbs_package_available": True,
            "rootless_podman_ready": True,
            "user_namespaces_enabled": True,
            "cgroups_v2_ready": True,
            "controller_db_is_local": True,
            "admin_owned_files": ["etc/cuprum/admin-policy.conf"],
        },
        {
            "hostname": "exec-01",
            "os_distro": "debian-13",
            "arch": "amd64",
            "ssh_reachable": True,
            "openpbs_package_available": True,
            "rootless_podman_ready": True,
            "user_namespaces_enabled": True,
            "cgroups_v2_ready": True,
            "controller_db_is_local": True,
        },
    ]

    manifest_path = tmp_path / "cluster.json"
    hosts_path = tmp_path / "hosts.json"
    target_root = tmp_path / "cluster-root"
    manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
    hosts_path.write_text(json.dumps(hosts), encoding="utf-8")

    admin_file = target_root / "pbs-ctrl" / "etc" / "cuprum" / "admin-policy.conf"
    admin_file.parent.mkdir(parents=True, exist_ok=True)
    admin_file.write_text("site_keep=1\n", encoding="utf-8")

    # 1. Unapproved apply must fail closed
    unapproved = subprocess.run(
        [
            str(cuprum_bin),
            "hpc",
            "bootstrap",
            "apply",
            "--manifest",
            str(manifest_path),
            "--hosts",
            str(hosts_path),
            "--target-root",
            str(target_root),
            "--approved-by",
            "admin01",
            "--json",
        ],
        capture_output=True,
        text=True,
    )
    assert unapproved.returncode != 0

    # 2. Approved apply -> upgrade -> rollback -> uninstall
    res1 = subprocess.run(
        [
            str(cuprum_bin),
            "hpc",
            "bootstrap",
            "apply",
            "--manifest",
            str(manifest_path),
            "--hosts",
            str(hosts_path),
            "--target-root",
            str(target_root),
            "--approved-by",
            "admin01",
            "--approve",
            "--version",
            "0.1.0",
            "--json",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    state1 = json.loads(res1.stdout)
    assert state1["qualified"] is True
    assert state1["status"] == "qualified"

    res_up = subprocess.run(
        [
            str(cuprum_bin),
            "hpc",
            "bootstrap",
            "upgrade",
            "--manifest",
            str(manifest_path),
            "--hosts",
            str(hosts_path),
            "--target-root",
            str(target_root),
            "--approved-by",
            "admin01",
            "--approve",
            "--version",
            "0.2.0",
            "--json",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    assert json.loads(res_up.stdout)["current_version"] == "0.2.0"

    res_rb = subprocess.run(
        [
            str(cuprum_bin),
            "hpc",
            "bootstrap",
            "rollback",
            "--target-root",
            str(target_root),
            "--json",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    assert json.loads(res_rb.stdout)["current_version"] == "0.1.0"

    res_un = subprocess.run(
        [
            str(cuprum_bin),
            "hpc",
            "bootstrap",
            "uninstall",
            "--target-root",
            str(target_root),
            "--json",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    assert json.loads(res_un.stdout)["status"] == "uninstalled"
    assert admin_file.read_text(encoding="utf-8") == "site_keep=1\n"
