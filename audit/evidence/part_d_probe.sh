#!/usr/bin/env bash
set -u
export CUPRUM_HOME=/mnt/d/cuprum
WS="/tmp/cuprum-partd-ws"
rm -rf "${WS}"
mkdir -p "${WS}"

echo "=== 1. NVIDIA-SMI & WSLG CHECK ==="
which nvidia-smi 2>&1 || true
nvidia-smi --query-gpu=name,memory.total,driver_version --format=csv,noheader,nounits 2>&1 || true
ls -la /mnt/wslg/.X11-unix /run/user/1000/wayland-0 2>&1 || true

echo "=== 2. ISOLATED DAEMON STREAMING, CANCEL, BACKUP, RESTORE, DRIVE & COLAB REPRODUCTIONS ==="
/opt/cuprum/venv/bin/python - <<'PY'
import json, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, "/mnt/d/cuprum/interfaces/python")
from cuprum_api.ipc import UnixSocketTransport

tmp = Path("/tmp/cuprum-partd-ws")
sock = tmp / "daemon.sock"
env = {
    "PATH": "/usr/lib/wsl/lib:/usr/local/bin:/usr/bin:/bin",
    "CUPRUM_HOME": "/mnt/d/cuprum",
    "CUPRUM_REGISTRY_PATH": "/mnt/d/cuprum/registry/data/electronics-tools.json",
    "CUPRUM_SQLITE_PATH": str(tmp / "cuprum.sqlite"),
    "CUPRUM_WORKSPACE_ROOT": str(tmp / "ws"),
    "CUPRUM_SOCKET_PATH": str(sock),
}
p = subprocess.Popen(["/usr/local/bin/cuprumd"], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
try:
    p.stdout.readline()
    t0 = time.time()
    while time.time() < t0 + 3.0 and not sock.exists():
        time.sleep(0.05)
    t = UnixSocketTransport(str(sock))
    env_res = t.call("discover_environment")
    print("DISCOVER_ENV_WITH_WSL_LIB_PATH:", json.dumps({"gpu": env_res.get("gpu"), "gui_display_available": env_res.get("gui_display_available")}))
    ana = t.call("analyze_workload", {"tool_id": "ngspice", "input_file_size_mb": 2.0})
    jid = ana["routing"]["job_id"]
    t.call("confirm_execution", {"job_id": jid, "selected_environment": "local", "confirmed_by_user": True})
    events = list(t.call_stream("start_job", {"job_id": jid}))
    print("STREAM_EVENTS:", len(events), [(e.get("type"), e.get("percentage"), e.get("status")) for e in events])
    canc = t.call("cancel_job", {"job_id": jid})
    print("CANCEL_STATE:", canc["state"])
    bk = t.call("backup_create", {"clean_shutdown": False})
    print("BACKUP_OK:", Path(bk["archive_path"]).name, "sha_len=", len(bk["archive_sha256"]))
    res = t.call("restore_archive", {
        "archive_path": bk["archive_path"],
        "expected_sha256": bk["archive_sha256"],
        "target_workspace_root": str(tmp / "ws_restored")
    })
    print("RESTORE_OK:", res["status"])
    try:
        ds = t.call("adapter_external_op", {
            "service": "google_drive",
            "operation": "sync_bidirectional",
            "idempotent": True,
            "adapter_payload": {"local_path": str(tmp / "ws"), "target_subfolder": "registry"}
        })
        print("DRIVE_SYNC:", ds)
    except Exception as exc:
        print("DRIVE_SYNC_REPRODUCED_FAIL:", type(exc).__name__, exc)
    try:
        ca = t.call("adapter_external_op", {
            "service": "google_colab",
            "operation": "authenticate",
            "idempotent": False,
            "adapter_payload": {}
        })
        print("COLAB_AUTH:", ca)
    except Exception as exc:
        print("COLAB_AUTH_REPRODUCED_FAIL:", type(exc).__name__, exc)
finally:
    p.terminate()
    p.wait(timeout=5)
PY
rm -rf "${WS}"
