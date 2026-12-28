from pathlib import Path
import shutil
import subprocess

REPO_ROOT = Path(__file__).resolve().parents[1]
HPC_PACKAGING = REPO_ROOT / "packaging" / "hpc"
DEB_SCRIPT = REPO_ROOT / "distribution" / "linux" / "build-hpc-deb.sh"

REQUIRED_HARDENING = (
    "NoNewPrivileges=yes",
    "ProtectSystem=strict",
    "ProtectHome=yes",
    "PrivateTmp=yes",
    "RestrictSUIDSGID=yes",
    "LockPersonality=yes",
    "Restart=on-failure",
    "ReadWritePaths=",
)


def test_systemd_units_exist_and_are_hardened() -> None:
    for unit_name in ("cuprum-controller.service", "cuprum-agent.service"):
        path = HPC_PACKAGING / unit_name
        assert path.is_file(), f"missing {path}"
        text = path.read_text(encoding="utf-8")
        for directive in REQUIRED_HARDENING:
            assert directive in text, f"{unit_name} missing hardening directive {directive}"
        assert "User=root" not in text, f"{unit_name} must not run as root"
        assert "CapabilityBoundingSet=\n" in text, f"{unit_name} must drop bounding capabilities"


def test_rpm_spec_has_required_fields_and_binaries() -> None:
    spec_path = HPC_PACKAGING / "cuprum-hpc.spec"
    assert spec_path.is_file(), f"missing {spec_path}"
    text = spec_path.read_text(encoding="utf-8")
    for token in (
        "Name:",
        "Version:",
        "Release:",
        "Summary:",
        "License:",
        "cuprum_controller",
        "cuprum_agent",
        "cuprum_mcp",
        "cuprum-controller.service",
        "cuprum-agent.service",
        "%systemd_post",
    ):
        assert token in text, f"cuprum-hpc.spec missing {token}"


def test_build_hpc_deb_script_bash_syntax() -> None:
    assert DEB_SCRIPT.is_file(), f"missing {DEB_SCRIPT}"
    bash = shutil.which("bash")
    assert bash is not None, "bash is required for syntax validation"
    res = subprocess.run([bash, "-n", str(DEB_SCRIPT)], capture_output=True, text=True, check=False)
    assert res.returncode == 0, f"bash -n failed: {res.stderr}"
    text = DEB_SCRIPT.read_text(encoding="utf-8")
    for token in ("cuprum_controller", "cuprum_agent", "cuprum_mcp", "sha256sum", "dpkg-deb"):
        assert token in text, f"build-hpc-deb.sh missing {token}"
