from __future__ import annotations

import os
import shutil
import struct
import subprocess
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent


def _elf64_stub(e_machine: int) -> bytes:
    header = bytearray(64)
    header[0:4] = b"\x7fELF"
    header[4] = 2  # ELFCLASS64
    header[5] = 1  # ELFDATA2LSB
    header[6] = 1  # EV_CURRENT
    struct.pack_into("<H", header, 16, 2)  # ET_EXEC
    struct.pack_into("<H", header, 18, e_machine)
    return bytes(header) + b"\x00" * 64


def test_debian_systemd_unit_is_rootless_user_service() -> None:
    unit = (REPO_ROOT / "packaging" / "debian" / "cuprumd.service").read_text(encoding="utf-8")
    assert "WantedBy=default.target" in unit
    assert "NoNewPrivileges=yes" in unit
    assert "PrivateTmp=yes" in unit
    assert "User=root" not in unit
    assert "ExecStart=/usr/bin/cuprumd" in unit

    control = (REPO_ROOT / "packaging" / "debian" / "control.in").read_text(encoding="utf-8")
    assert "Package: cuprum" in control
    assert "Depends: @DEPENDS@" in control
    assert "Recommends: podman, buildah, skopeo" in control


def test_maintainer_scripts_preserve_user_data_and_never_start_root_daemon() -> None:
    postinst = (REPO_ROOT / "packaging" / "debian" / "postinst").read_text(encoding="utf-8")
    prerm = (REPO_ROOT / "packaging" / "debian" / "prerm").read_text(encoding="utf-8")
    postrm = (REPO_ROOT / "packaging" / "debian" / "postrm").read_text(encoding="utf-8")

    assert "systemctl start" not in postinst
    assert "systemctl enable" not in postinst
    for script in (postinst, prerm, postrm):
        assert "/home" not in script
        assert "~/Cuprum" not in script
        assert "$HOME/Cuprum" not in script

    # Purge only clears system config dirs, never user home directories.
    assert "purge)" in postrm
    assert "/etc/cuprum" in postrm


@pytest.mark.skipif(sys.platform != "linux", reason="Linux ELF / dpkg-deb packaging test")
def test_build_deb_rejects_mismatched_elf_architecture(tmp_path: Path) -> None:
    if shutil.which("dpkg-deb") is None:
        pytest.skip("dpkg-deb unavailable")

    bin_dir = tmp_path / "arm64-bins"
    bin_dir.mkdir()
    for name in ("cuprum", "cuprumd"):
        p = bin_dir / name
        p.write_bytes(_elf64_stub(183))  # EM_AARCH64
        os.chmod(p, 0o755)

    out_dir = tmp_path / "out"
    res = subprocess.run(
        [
            "bash",
            str(REPO_ROOT / "distribution" / "linux" / "build-deb.sh"),
            "--version",
            "0.1.0",
            "--arch",
            "amd64",
            "--bin-dir",
            str(bin_dir),
            "--out-dir",
            str(out_dir),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert res.returncode != 0
    assert "ARCHITECTURE ERROR" in res.stderr
