"""Integration and cryptographic security tests for Cuprum installers and CLI bootstrap."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import time
import uuid
from pathlib import Path

import jsonschema
import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
DIST_DIR = ROOT_DIR / "distribution"


def _find_rust_bin(name: str) -> Path | None:
    exe = f"{name}.exe" if os.name == "nt" else name
    candidates = [
        ROOT_DIR / "core" / "rust" / "target" / "debug" / exe,
        ROOT_DIR / "core" / "rust" / "target" / "release" / exe,
        Path("/mnt/d/Electronics/cache/rust-target-linux/release") / name,
        Path("/mnt/d/Electronics/cache/rust-target-linux/debug") / name,
        Path("/usr/local/bin") / name,
    ]
    for cand in candidates:
        if cand.exists() and cand.is_file():
            return cand
    found = shutil.which(exe)
    return Path(found) if found else None


def _host_arch() -> str:
    import platform

    m = platform.machine().lower()
    if m in {"x86_64", "amd64"}:
        return "amd64"
    if m in {"aarch64", "arm64"}:
        return "arm64"
    return m


def test_release_manifest_schema_and_gitignore_safety() -> None:
    schema = json.loads(
        (DIST_DIR / "common" / "release-manifest.schema.json").read_text(encoding="utf-8")
    )
    template = json.loads(
        (DIST_DIR / "common" / "release-manifest.template.json").read_text(encoding="utf-8")
    )
    jsonschema.validate(template, schema)

    gitignore = (ROOT_DIR / ".gitignore").read_text(encoding="utf-8")
    for pattern in (
        "distribution/release/*.tar.gz",
        "distribution/release/manifest.json",
        "distribution/release/checksums.txt",
        "distribution/release/*.sig",
    ):
        assert pattern in gitignore, f"Missing '{pattern}' in .gitignore"


def test_powershell_and_bash_scripts_syntax() -> None:
    if os.name == "nt":
        ps1_files = list((DIST_DIR / "windows").glob("*.ps1")) + list(
            (ROOT_DIR / "launcher").glob("*.ps1")
        )
        assert len(ps1_files) >= 4
        for script in ps1_files:
            cmd = (
                "$errs = $null; "
                f"[void][System.Management.Automation.Language.Parser]::ParseFile('{script}', [ref]$null, [ref]$errs); "
                "if ($errs -and $errs.Count -gt 0) { $errs | ForEach-Object { Write-Error $_ }; exit 1 }"
            )
            res = subprocess.run(
                ["powershell", "-NoProfile", "-Command", cmd],
                capture_output=True,
                text=True,
                check=False,
            )
            assert res.returncode == 0, f"PowerShell syntax error in {script}: {res.stderr}"
    else:
        sh_files = (
            list((DIST_DIR / "common").glob("*.sh"))
            + list((DIST_DIR / "linux").glob("*.sh"))
            + list((ROOT_DIR / "installer").glob("*.sh"))
        )
        assert len(sh_files) >= 6
        for script in sh_files:
            res = subprocess.run(["bash", "-n", str(script)], capture_output=True, text=True, check=False)
            assert res.returncode == 0, f"Bash syntax error in {script}: {res.stderr}"


@pytest.mark.skipif(os.name != "nt", reason="Windows .NET cryptographic verify test runs on Windows")
def test_windows_installer_verifies_signed_manifest_and_blocks_tampering(tmp_path: Path) -> None:
    arch = _host_arch()
    bundle = tmp_path / "bundle"
    bundle.mkdir()
    artifact = bundle / f"cuprum-linux-{arch}.tar.gz"
    artifact.write_bytes(b"fake-cuprum-release-archive-bytes-for-hash-check")
    sha = hashlib.sha256(artifact.read_bytes()).hexdigest()

    manifest = {
        "schema_version": "1.0",
        "version": "0.1.0",
        "channel": "stable",
        "release_date": "2026-12-13T10:00:00Z",
        "repository": "https://github.com/callmetechnophile/cuprum",
        "supported_debian_versions": ["debian-12-bookworm", "debian-13-trixie"],
        "minimum_installer_version": "0.1.0",
        "signature_algorithm": "rsa-sha256-x509",
        "signature_file": "manifest.json.sig",
        "artifacts": {
            arch: {
                "filename": artifact.name,
                "architecture": arch,
                "size_bytes": artifact.stat().st_size,
                "sha256": sha,
            }
        },
    }
    manifest_path = bundle / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2), encoding="utf-8")

    cert_path = tmp_path / "release-test.cer"
    wrong_cert = tmp_path / "wrong-test.cer"
    sig_path = bundle / "manifest.json.sig"

    # Generate real RSA-2048 X.509 self-signed cert via .NET CertificateRequest (built into Windows PowerShell)
    sign_ps = f"""
$rsa = [System.Security.Cryptography.RSA]::Create(2048)
$req = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new(
    "CN=Cuprum Test Release", $rsa,
    [System.Security.Cryptography.HashAlgorithmName]::SHA256,
    [System.Security.Cryptography.RSASignaturePadding]::Pkcs1)
$now = [DateTimeOffset]::UtcNow
$cert = $req.CreateSelfSigned($now.AddMinutes(-5), $now.AddDays(30))
[System.IO.File]::WriteAllBytes('{cert_path}', $cert.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert))
$bytes = [System.IO.File]::ReadAllBytes('{manifest_path}')
$sig = $rsa.SignData($bytes, [System.Security.Cryptography.HashAlgorithmName]::SHA256, [System.Security.Cryptography.RSASignaturePadding]::Pkcs1)
[System.IO.File]::WriteAllBytes('{sig_path}', $sig)

$rsa2 = [System.Security.Cryptography.RSA]::Create(2048)
$req2 = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new(
    "CN=Untrusted", $rsa2,
    [System.Security.Cryptography.HashAlgorithmName]::SHA256,
    [System.Security.Cryptography.RSASignaturePadding]::Pkcs1)
$cert2 = $req2.CreateSelfSigned($now.AddMinutes(-5), $now.AddDays(30))
[System.IO.File]::WriteAllBytes('{wrong_cert}', $cert2.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert))
"""
    gen = subprocess.run(["powershell", "-NoProfile", "-Command", sign_ps], capture_output=True, text=True, check=False)
    assert gen.returncode == 0, f"Cert generation failed: {gen.stderr}"

    win_install = DIST_DIR / "windows" / "install.ps1"

    # 1. Valid signed bundle passes -VerifyOnly
    ok = subprocess.run(
        [
            "powershell", "-NoProfile", "-ExecutionPolicy", "Bypass",
            "-File", str(win_install),
            "-ReleaseDir", str(bundle),
            "-CertPath", str(cert_path),
            "-VerifyOnly",
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert ok.returncode == 0, f"Valid bundle should pass verification: {ok.stderr}\n{ok.stdout}"
    assert "Verified release v0.1.0" in ok.stdout

    # 2. Wrong trusted certificate fails closed
    bad_cert = subprocess.run(
        [
            "powershell", "-NoProfile", "-ExecutionPolicy", "Bypass",
            "-File", str(win_install),
            "-ReleaseDir", str(bundle),
            "-CertPath", str(wrong_cert),
            "-VerifyOnly",
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert bad_cert.returncode != 0
    assert "signature verification FAILED" in (bad_cert.stderr + bad_cert.stdout)

    # 3. Tampered archive bytes fail SHA-256 verification
    orig_bytes = artifact.read_bytes()
    artifact.write_bytes(orig_bytes + b"tampered")
    bad_hash = subprocess.run(
        [
            "powershell", "-NoProfile", "-ExecutionPolicy", "Bypass",
            "-File", str(win_install),
            "-ReleaseDir", str(bundle),
            "-CertPath", str(cert_path),
            "-VerifyOnly",
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert bad_hash.returncode != 0
    assert "SHA-256 mismatch" in (bad_hash.stderr + bad_hash.stdout)
    artifact.write_bytes(orig_bytes)

    # 4. Tampered manifest fails signature verification
    manifest_path.write_text(manifest_path.read_text(encoding="utf-8").replace("0.1.0", "9.9.9"), encoding="utf-8")
    bad_man = subprocess.run(
        [
            "powershell", "-NoProfile", "-ExecutionPolicy", "Bypass",
            "-File", str(win_install),
            "-ReleaseDir", str(bundle),
            "-CertPath", str(cert_path),
            "-VerifyOnly",
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert bad_man.returncode != 0


@pytest.mark.skipif(os.name == "nt", reason="Linux curl installer sandbox runs natively inside Debian")
def test_linux_packaging_signature_verification_reject_non_debian_and_lifecycle(tmp_path: Path) -> None:
    cuprum_bin = _find_rust_bin("cuprum")
    cuprumd_bin = _find_rust_bin("cuprumd")
    if cuprum_bin is None or cuprumd_bin is None:
        pytest.skip("Compiled Linux cuprum/cuprumd binaries required for packaging test")

    arch = _host_arch()
    bin_stage = tmp_path / "bin_stage"
    bin_stage.mkdir()
    shutil.copy2(cuprum_bin, bin_stage / "cuprum")
    shutil.copy2(cuprumd_bin, bin_stage / "cuprumd")

    priv_key = tmp_path / "signing.key"
    pub_cert = tmp_path / "signing.crt"
    subprocess.run(
        [
            "openssl", "req", "-x509", "-newkey", "rsa:2048",
            "-keyout", str(priv_key), "-out", str(pub_cert),
            "-days", "7", "-nodes", "-subj", "/CN=Cuprum Test Signer",
        ],
        check=True,
        capture_output=True,
    )

    # Missing --cert must fail closed at package time
    arch_flag = "--amd64-bin-dir" if arch == "amd64" else "--arm64-bin-dir"
    no_cert_pkg = subprocess.run(
        [
            "bash", str(DIST_DIR / "common" / "package-release.sh"),
            "--version", "0.1.0",
            arch_flag, str(bin_stage),
            "--out-dir", str(tmp_path / "rel_nocert"),
            "--signing-key", str(priv_key),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert no_cert_pkg.returncode != 0, "package-release.sh must fail closed without --cert"

    rel_v1 = tmp_path / "rel_0_1_0"
    subprocess.run(
        [
            "bash", str(DIST_DIR / "common" / "package-release.sh"),
            "--version", "0.1.0",
            arch_flag, str(bin_stage),
            "--out-dir", str(rel_v1),
            "--signing-key", str(priv_key),
            "--cert", str(pub_cert),
        ],
        check=True,
    )
    assert "BEGIN CERTIFICATE" in (rel_v1 / "install.sh").read_text(encoding="utf-8")
    assert "BEGIN CERTIFICATE" in (rel_v1 / "install.ps1").read_text(encoding="utf-8")
    for sig_name in ("manifest.json.sig", "install.sh.sig", "install.ps1.sig", "sbom.cdx.json.sig"):
        assert (rel_v1 / sig_name).exists(), f"Missing release signature {sig_name}"

    # Validate packaged manifest against schema
    schema = json.loads((DIST_DIR / "common" / "release-manifest.schema.json").read_text(encoding="utf-8"))
    manifest = json.loads((rel_v1 / "manifest.json").read_text(encoding="utf-8"))
    jsonschema.validate(manifest, schema)

    tarball = rel_v1 / f"cuprum-linux-{arch}.tar.gz"
    verify_sh = DIST_DIR / "common" / "checksum-verify.sh"

    # Valid verification passes
    ok = subprocess.run(
        [
            "bash", str(verify_sh),
            "--manifest", str(rel_v1 / "manifest.json"),
            "--signature", str(rel_v1 / "manifest.json.sig"),
            "--artifact", str(tarball),
            "--arch", arch,
            "--cert", str(pub_cert),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert ok.returncode == 0, ok.stderr

    # Missing cert fails closed
    no_cert = subprocess.run(
        [
            "bash", str(verify_sh),
            "--manifest", str(rel_v1 / "manifest.json"),
            "--signature", str(rel_v1 / "manifest.json.sig"),
            "--artifact", str(tarball),
            "--arch", arch,
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert no_cert.returncode != 0

    # Tier 3 OS (Android / ChromeOS / embedded) is rejected cleanly without touching filesystem
    fake_android = tmp_path / "os-release-android"
    fake_android.write_text('ID=android\nPRETTY_NAME="Android Linux"\n', encoding="utf-8")
    env_and = os.environ.copy()
    env_and["CUPRUM_OS_RELEASE_PATH"] = str(fake_android)
    env_and["HOME"] = str(tmp_path / "home")
    res_and = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "install.sh"),
            "--workspace", str(tmp_path / "ws_never_created"),
            "--release-dir", str(rel_v1),
            "--cert", str(pub_cert),
            "--non-interactive",
        ],
        env=env_and,
        capture_output=True,
        text=True,
        check=False,
    )
    assert res_and.returncode != 0
    assert "Unsupported Linux platform" in res_and.stderr
    assert not (tmp_path / "ws_never_created" / "config").exists()

    # Supported non-Debian Tier 2 Linux distributions (Ubuntu, Fedora, Alpine) install cleanly into sandboxed workspace
    for tag, os_txt in [
        ("ubuntu", 'ID=ubuntu\nID_LIKE=debian\nVERSION_ID="24.04"\nPRETTY_NAME="Ubuntu 24.04.1 LTS"\n'),
        ("fedora", 'ID=fedora\nVERSION_ID=41\nPRETTY_NAME="Fedora Linux 41 (Workstation Edition)"\n'),
        ("alpine", 'ID=alpine\nVERSION_ID=3.21.0\nPRETTY_NAME="Alpine Linux v3.21"\n'),
    ]:
        fake_os = tmp_path / f"os-release-{tag}"
        fake_os.write_text(os_txt, encoding="utf-8")
        ws_t = tmp_path / f"ws_{tag}"
        bin_t = tmp_path / f"bin_{tag}"
        sysd_t = tmp_path / f"sysd_{tag}"
        home_t = tmp_path / f"home_{tag}"
        home_t.mkdir(parents=True, exist_ok=True)
        env_t = os.environ.copy()
        env_t["CUPRUM_OS_RELEASE_PATH"] = str(fake_os)
        env_t["CUPRUM_IGNORE_DISK_MIN"] = "1"
        env_t["HOME"] = str(home_t)
        res_t = subprocess.run(
            [
                "bash", str(DIST_DIR / "linux" / "install.sh"),
                "--workspace", str(ws_t),
                "--release-dir", str(rel_v1),
                "--cert", str(pub_cert),
                "--bin-dir", str(bin_t),
                "--systemd-dir", str(sysd_t),
                "--skip-packages",
                "--skip-systemd",
                "--skip-doctor",
                "--non-interactive",
            ],
            env=env_t,
            capture_output=True,
            text=True,
            check=False,
        )
        assert res_t.returncode == 0, f"{tag} install failed:\n{res_t.stdout}\n{res_t.stderr}"
        yaml_t = (ws_t / "config" / "installation.yaml").read_text(encoding="utf-8")
        assert f'platform: "{tag}"' in yaml_t, f"Expected platform={tag} in {yaml_t}"

    # Valid Debian 13 sandboxed fresh install + interrupted checkpoint recovery + upgrade + uninstall preserve data
    fake_deb = tmp_path / "os-release-debian"
    fake_deb.write_text('ID=debian\nVERSION_ID="13"\nPRETTY_NAME="Debian GNU/Linux 13 (trixie)"\n', encoding="utf-8")
    ws = tmp_path / "ws"
    bin_dir = tmp_path / "usr_local_bin"
    sysd_dir = tmp_path / "systemd"
    home_dir = tmp_path / "home"
    home_dir.mkdir(parents=True, exist_ok=True)
    # Seed interrupted checkpoint to test recovery
    (ws / "metadata").mkdir(parents=True, exist_ok=True)
    (ws / "metadata" / "install-checkpoint.json").write_text('{"stage":"interrupted"}', encoding="utf-8")

    env_deb = os.environ.copy()
    env_deb["CUPRUM_OS_RELEASE_PATH"] = str(fake_deb)
    env_deb["CUPRUM_IGNORE_DISK_MIN"] = "1"
    env_deb["HOME"] = str(home_dir)

    inst = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "install.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_v1),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages",
            "--skip-systemd",
            "--skip-doctor",
            "--non-interactive",
        ],
        env=env_deb,
        capture_output=True,
        text=True,
        check=False,
    )
    assert inst.returncode == 0, f"Install failed:\n{inst.stdout}\n{inst.stderr}"
    assert (bin_dir / "cuprum").exists()
    assert (bin_dir / "cuprumd").exists()
    yaml_txt = (ws / "config" / "installation.yaml").read_text(encoding="utf-8")
    assert 'version: "0.1.0"' in yaml_txt
    assert "application_updates: notify_only" in yaml_txt
    assert "tool_version_discovery_days: 14" in yaml_txt
    assert "tool_updates: user_authorized" in yaml_txt
    assert not (ws / "metadata" / "install-checkpoint.json").exists()

    # Create user project & backup artifacts that must survive upgrade and uninstall
    (ws / "projects" / "amplifier.spice").write_text("* user schematic", encoding="utf-8")
    (ws / "backups" / "session.tar.gz").write_bytes(b"backup-bytes")

    # Upgrade to v0.2.0 via update.sh --yes
    rel_v2 = tmp_path / "rel_0_2_0"
    subprocess.run(
        [
            "bash", str(DIST_DIR / "common" / "package-release.sh"),
            "--version", "0.2.0",
            arch_flag, str(bin_stage),
            "--out-dir", str(rel_v2),
            "--signing-key", str(priv_key),
            "--cert", str(pub_cert),
        ],
        check=True,
    )
    upd = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "update.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_v2),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages",
            "--skip-systemd",
            "--skip-doctor",
            "--yes",
        ],
        env={**env_deb, "CUPRUM_BIN_DIR": str(bin_dir), "CUPRUM_SYSTEMD_DIR": str(sysd_dir)},
        capture_output=True,
        text=True,
        check=False,
    )
    assert upd.returncode == 0, f"Update failed:\n{upd.stdout}\n{upd.stderr}"
    assert 'version: "0.2.0"' in (ws / "config" / "installation.yaml").read_text(encoding="utf-8")
    assert (ws / "projects" / "amplifier.spice").exists()

    # P1.0 failure injection: a signed manifest with a corrupted release archive must
    # fail checksum verification before replacing either installed executable/config.
    before_cli = hashlib.sha256((bin_dir / "cuprum").read_bytes()).hexdigest()
    before_daemon = hashlib.sha256((bin_dir / "cuprumd").read_bytes()).hexdigest()
    rel_bad = tmp_path / "rel_bad_0_3_0"
    subprocess.run(
        [
            "bash", str(DIST_DIR / "common" / "package-release.sh"),
            "--version", "0.3.0",
            arch_flag, str(bin_stage),
            "--out-dir", str(rel_bad),
            "--signing-key", str(priv_key),
            "--cert", str(pub_cert),
        ],
        check=True,
    )
    bad_archive = rel_bad / f"cuprum-linux-{arch}.tar.gz"
    bad_archive.write_bytes(bad_archive.read_bytes() + b"intentional-corruption")
    rejected = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "update.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_bad),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages",
            "--skip-systemd",
            "--skip-doctor",
            "--yes",
        ],
        env={**env_deb, "CUPRUM_BIN_DIR": str(bin_dir), "CUPRUM_SYSTEMD_DIR": str(sysd_dir)},
        capture_output=True,
        text=True,
        check=False,
    )
    assert rejected.returncode != 0, "Corrupted release archive must be rejected"
    assert "Checksum mismatch" in (rejected.stdout + rejected.stderr)
    assert hashlib.sha256((bin_dir / "cuprum").read_bytes()).hexdigest() == before_cli
    assert hashlib.sha256((bin_dir / "cuprumd").read_bytes()).hexdigest() == before_daemon
    assert 'version: "0.2.0"' in (ws / "config" / "installation.yaml").read_text(encoding="utf-8")
    assert (ws / "projects" / "amplifier.spice").read_text(encoding="utf-8") == "* user schematic"
    assert (ws / "backups" / "session.tar.gz").read_bytes() == b"backup-bytes"
    assert (ws / "metadata" / "install-checkpoint.json").exists()

    # P1.0 recovery: rerun the last trusted bundle to clear the interrupted checkpoint.
    recovered = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "install.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_v2),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages",
            "--skip-systemd",
            "--skip-doctor",
            "--non-interactive",
            "--repair",
        ],
        env=env_deb,
        capture_output=True,
        text=True,
        check=False,
    )
    assert recovered.returncode == 0, f"Recovery failed:\n{recovered.stdout}\n{recovered.stderr}"
    assert not (ws / "metadata" / "install-checkpoint.json").exists()
    assert 'version: "0.2.0"' in (ws / "config" / "installation.yaml").read_text(encoding="utf-8")
    assert hashlib.sha256((bin_dir / "cuprum").read_bytes()).hexdigest() == before_cli
    assert hashlib.sha256((bin_dir / "cuprumd").read_bytes()).hexdigest() == before_daemon

    # Uninstall safely preserves projects & backups by default
    uninst = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "uninstall.sh"),
            "--workspace", str(ws),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-systemd",
        ],
        env=env_deb,
        capture_output=True,
        text=True,
        check=False,
    )
    assert uninst.returncode == 0, uninst.stderr
    assert not (bin_dir / "cuprum").exists()
    assert not (ws / "cache").exists()
    assert (ws / "projects" / "amplifier.spice").exists()
    assert (ws / "backups" / "session.tar.gz").exists()

    # P1.4: verify packaged install.sh embeds pinned trust root and installs cleanly WITHOUT --cert,
    # and verify extracted release tarball runs standalone from /tmp without Git checkout or CUPRUM_HOME.
    ws_pinned = tmp_path / "ws_pinned"
    bin_pinned = tmp_path / "bin_pinned"
    sysd_pinned = tmp_path / "sysd_pinned"
    res_pinned = subprocess.run(
        [
            "bash", str(rel_v1 / "install.sh"),
            "--workspace", str(ws_pinned),
            "--release-dir", str(rel_v1),
            "--bin-dir", str(bin_pinned),
            "--systemd-dir", str(sysd_pinned),
            "--skip-packages",
            "--skip-systemd",
            "--skip-doctor",
            "--non-interactive",
        ],
        env={**env_deb, "CUPRUM_BIN_DIR": str(bin_pinned), "CUPRUM_SYSTEMD_DIR": str(sysd_pinned)},
        capture_output=True,
        text=True,
        check=False,
    )
    assert res_pinned.returncode == 0, f"Pinned install failed:\n{res_pinned.stdout}\n{res_pinned.stderr}"
    assert (ws_pinned / "interfaces" / "python" / "pyproject.toml").exists()
    assert (ws_pinned / "adapters" / "external_adapter.py").exists()
    assert (ws_pinned / "environments" / "icdesign" / "Containerfile").exists()

    # Extracted tarball standalone execution from cwd=/tmp with no CUPRUM_HOME or repo checkout
    extract_root = tmp_path / "extracted_standalone"
    extract_root.mkdir()
    subprocess.run(["tar", "-xzf", str(tarball), "-C", str(extract_root)], check=True)
    bundle_root = extract_root / "cuprum"
    assert (bundle_root / "interfaces" / "python" / "pyproject.toml").exists()
    assert (bundle_root / "systemd" / "cuprumd.service.template").exists()
    assert (bundle_root / "registry" / "data" / "electronics-tools.json").exists()
    assert (bundle_root / "registry" / "schema" / "tool-registry.schema.json").exists()

    st_env = {
        k: v
        for k, v in os.environ.items()
        if k not in {
            "CUPRUM_HOME",
            "CUPRUM_WORKSPACE_ROOT",
            "CUPRUM_REGISTRY_PATH",
            "CUPRUM_SQLITE_PATH",
            "CUPRUM_SOCKET_PATH",
            "CUPRUM_DISABLE_AUTO_SYNC",
        }
    }
    st_sock = tmp_path / "standalone.sock"
    st_env["HOME"] = str(tmp_path / "st_home")
    Path(st_env["HOME"]).mkdir(parents=True, exist_ok=True)
    st_env["CUPRUM_SOCKET_PATH"] = str(st_sock)
    st_env["CUPRUM_DISABLE_AUTO_SYNC"] = "1"
    st_proc = subprocess.Popen(
        [str(bundle_root / "bin" / "cuprumd")],
        cwd="/tmp",
        env=st_env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        assert st_proc.stdout is not None
        st_ready = st_proc.stdout.readline()
        assert "listening on" in st_ready, f"Standalone daemon failed to listen: {st_ready}"
        deadline = time.time() + 3.0
        while time.time() < deadline and not st_sock.exists():
            time.sleep(0.05)

        def run_standalone(*args: str) -> dict:
            out = subprocess.check_output(
                [str(bundle_root / "bin" / "cuprum"), "--socket", str(st_sock), *args],
                cwd="/tmp",
                env=st_env,
                text=True,
            )
            return json.loads(out)

        assert run_standalone("status")["tools_loaded"] == 137
        assert run_standalone("doctor")["daemon_connected"] is True
        lib_list = run_standalone("library", "list")
        assert len(lib_list.get("tools", [])) == 137
    finally:
        st_proc.terminate()
        try:
            st_proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            st_proc.kill()


def test_cli_standalone_commands_bare_version_status_doctor_update_uninstall(tmp_path: Path) -> None:
    cuprumd = _find_rust_bin("cuprumd")
    cuprum = _find_rust_bin("cuprum")
    if cuprumd is None or cuprum is None:
        pytest.skip("Compiled cuprumd/cuprum Rust binaries missing")

    env = os.environ.copy()
    env["CUPRUM_HOME"] = str(ROOT_DIR)
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum.sqlite")
    env["CUPRUM_WORKSPACE_ROOT"] = str(tmp_path / "ws")
    env["CUPRUM_SHOW_STARTUP_BANNER"] = "0"

    if os.name == "nt":
        pytest.skip("Cuprum Rust CLI/daemon runs exclusively on Linux (including WSL2)")
    sock = tmp_path / "cuprum.sock"
    env["CUPRUM_SOCKET_PATH"] = str(sock)
    ep = ["--socket", str(sock)]

    proc = subprocess.Popen(
        [str(cuprumd)],
        cwd=str(ROOT_DIR),
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        assert proc.stdout is not None
        ready = proc.stdout.readline()
        assert "listening on" in ready
        if os.name != "nt":
            deadline = time.time() + 3.0
            while time.time() < deadline and not (tmp_path / "cuprum.sock").exists():
                time.sleep(0.05)

        def run_cli(*args: str) -> dict:
            out = subprocess.check_output([str(cuprum), *ep, *args], cwd=str(ROOT_DIR), env=env, text=True)
            return json.loads(out)

        bare = run_cli()
        assert bare["tools_loaded"] == 137
        assert bare["application"]["application"] == "cuprum"

        ver = run_cli("version")
        assert ver["application_update_policy"] == "notify_only"
        assert ver["tool_update_policy"] == "user_authorized"
        assert ver["tool_discovery_interval_days"] == 14

        status = run_cli("status")
        assert status["tools_loaded"] == 137

        doc = run_cli("doctor")
        assert doc["daemon_connected"] is True
        assert doc["schema_version"] >= 4

        upd = run_cli("update")
        assert upd["separation_enforced"] is True

        uninst = run_cli("uninstall")
        assert uninst["uninstall_ready"] is True
        assert "projects" in uninst["preserves_user_data_by_default"]
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()


@pytest.mark.skipif(os.name != "nt", reason="Windows PowerShell launcher quoting test runs on Windows")
def test_windows_launcher_forwards_flags_quotes_unicode_and_metacharacters(tmp_path: Path) -> None:
    import base64

    launcher_ps1 = ROOT_DIR / "launcher" / "cuprum.ps1"
    test_args = ["-d", "-v", "hello world", "it's", "Ωµα", "$HOME", "a&b|c;d(e)"]
    env = os.environ.copy()
    env["CUPRUM_LAUNCHER_DRY_RUN"] = "1"
    res = subprocess.run(
        [
            "powershell",
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            str(launcher_ps1),
            *test_args,
        ],
        env=env,
        capture_output=True,
        encoding="utf-8",
        check=False,
    )
    assert res.returncode == 0, res.stderr
    payload = json.loads(res.stdout)
    assert payload["args"] == test_args
    decoded_script = base64.b64decode(payload["script_b64"]).decode("utf-8")
    assert 'set -- "$__ca0" "$__ca1" "$__ca2" "$__ca3" "$__ca4" "$__ca5" "$__ca6"' in decoded_script
    for idx, val in enumerate(test_args):
        b64 = base64.b64encode(val.encode("utf-8")).decode("ascii")
        assert f'__ca{idx}="$(printf \'%s\' \'{b64}\' | base64 -d)"' in decoded_script

    # Also validate WslProvisioner.ps1 Format-CuprumWslHostArg & ConvertTo-CuprumWslPath
    wsl_prov = ROOT_DIR / "installer" / "windows" / "WslProvisioner.ps1"
    ps_check = (
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; "
        f". '{wsl_prov}'; "
        "$q = Format-CuprumWslHostArg \"it's `\"quoted`\" `$HOME\"; "
        "$w = ConvertTo-CuprumWslPath 'D:\\Projects\\My Sim (v1)'; "
        "Write-Output \"$q`n$w\""
    )
    prov_res = subprocess.run(
        ["powershell", "-NoProfile", "-Command", ps_check],
        capture_output=True,
        encoding="utf-8",
        check=False,
    )
    assert prov_res.returncode == 0, prov_res.stderr
    lines = prov_res.stdout.strip().splitlines()
    assert len(lines) == 2
    assert lines[0] == '"it\'s \\"quoted\\" $HOME"'
    assert lines[1] == "/mnt/d/Projects/My Sim (v1)"


@pytest.mark.skipif(os.name == "nt", reason="POSIX shell uninstall/reinstall checks require Linux/bash")
def test_linux_uninstall_cleans_runtime_and_shell_integration_before_clean_reinstall(tmp_path: Path) -> None:
    rel_dir = tmp_path / "rel"
    rel_dir.mkdir()
    ws = tmp_path / "ws"
    bin_dir = tmp_path / "bin"
    sysd_dir = tmp_path / "systemd"
    state_dir = tmp_path / "state"
    profile_script = tmp_path / "profile.d" / "cuprum.sh"
    home_dir = tmp_path / "home"
    fake_bin = tmp_path / "fake_bins"
    for d in (bin_dir, sysd_dir, state_dir, profile_script.parent, home_dir, fake_bin):
        d.mkdir(parents=True)

    (fake_bin / "cuprum").write_text("#!/usr/bin/env bash\nexit 0\n", encoding="utf-8")
    (fake_bin / "cuprumd").write_text("#!/usr/bin/env bash\nexit 0\n", encoding="utf-8")
    (fake_bin / "cuprum").chmod(0o755)
    (fake_bin / "cuprumd").chmod(0o755)

    priv_key = tmp_path / "key.pem"
    pub_cert = tmp_path / "cert.pem"
    subprocess.run(
        [
            "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
            "-keyout", str(priv_key), "-out", str(pub_cert),
            "-days", "1", "-subj", "/CN=Cuprum-Uninstall-Test",
        ],
        check=True,
        capture_output=True,
    )
    subprocess.run(
        [
            "bash", str(DIST_DIR / "common" / "package-release.sh"),
            "--version", "0.1.0",
            "--amd64-bin-dir", str(fake_bin),
            "--out-dir", str(rel_dir),
            "--signing-key", str(priv_key),
            "--cert", str(pub_cert),
        ],
        check=True,
        capture_output=True,
    )

    os_rel = tmp_path / "os-release"
    os_rel.write_text('ID=debian\nVERSION_ID="13"\nPRETTY_NAME="Debian GNU/Linux 13 (trixie)"\n', encoding="utf-8")
    env = {
        **os.environ,
        "HOME": str(home_dir),
        "CUPRUM_OS_RELEASE_PATH": str(os_rel),
        "CUPRUM_IGNORE_DISK_MIN": "1",
        "CUPRUM_STATE_HOME": str(state_dir),
        "CUPRUM_PROFILE_SCRIPT": str(profile_script),
    }

    inst1 = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "install.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_dir),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages", "--skip-systemd", "--skip-doctor", "--non-interactive",
        ],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert inst1.returncode == 0, inst1.stderr

    # Seed user project, shell profile, symlink, and runtime files
    (ws / "projects" / "sim.cir").write_text("* spice\n", encoding="utf-8")
    (ws / "backups" / "b1.tar.gz").write_text("bak", encoding="utf-8")
    profile_script.write_text("export CUPRUM_HOME=test\n", encoding="utf-8")
    (bin_dir / "cuprum-link").symlink_to(ws / "bin" / "cuprum")
    (state_dir / "cuprum.sock").write_text("", encoding="utf-8")
    (state_dir / "cuprum.sock.pid").write_text("99999", encoding="utf-8")
    (state_dir / "activation.lock").write_text("", encoding="utf-8")

    uninst = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "uninstall.sh"),
            "--workspace", str(ws),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-systemd",
        ],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert uninst.returncode == 0, uninst.stderr
    assert not (bin_dir / "cuprum").exists()
    assert not (bin_dir / "cuprumd").exists()
    assert not (bin_dir / "cuprum-link").exists()
    assert not profile_script.exists()
    assert not (state_dir / "cuprum.sock").exists()
    assert not (state_dir / "cuprum.sock.pid").exists()
    assert not (state_dir / "activation.lock").exists()
    assert not (ws / "adapters").exists()
    assert not (ws / "interfaces").exists()
    assert not (ws / "environments").exists()
    assert not (ws / "config").exists()
    assert (ws / "projects" / "sim.cir").exists()
    assert (ws / "backups" / "b1.tar.gz").exists()

    inst2 = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "install.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_dir),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages", "--skip-systemd", "--skip-doctor", "--non-interactive",
        ],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert inst2.returncode == 0, inst2.stderr
    assert (bin_dir / "cuprum").exists()
    assert (ws / "config" / "installation.yaml").exists()
    assert (ws / "projects" / "sim.cir").exists()
    assert profile_script.exists()


def _build_signed_test_bundle(
    work_dir: Path,
    rel_dir: Path,
    priv_key: Path,
    pub_cert: Path,
    version: str = "0.1.0",
    cuprum_exit: int = 0,
) -> None:
    rel_dir.mkdir(parents=True, exist_ok=True)
    fake_bin = work_dir / f"fake_bins_{version}"
    fake_bin.mkdir(parents=True, exist_ok=True)
    (fake_bin / "cuprum").write_text(f"#!/usr/bin/env bash\nexit {cuprum_exit}\n", encoding="utf-8")
    (fake_bin / "cuprumd").write_text("#!/usr/bin/env bash\nexit 0\n", encoding="utf-8")
    (fake_bin / "cuprum").chmod(0o755)
    (fake_bin / "cuprumd").chmod(0o755)
    if not priv_key.exists():
        subprocess.run(
            [
                "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                "-keyout", str(priv_key), "-out", str(pub_cert),
                "-days", "1", "-subj", "/CN=Cuprum-Qual-Test",
            ],
            check=True,
            capture_output=True,
        )
    arch_flag = "--arm64-bin-dir" if _host_arch() == "arm64" else "--amd64-bin-dir"
    subprocess.run(
        [
            "bash", str(DIST_DIR / "common" / "package-release.sh"),
            "--version", version,
            arch_flag, str(fake_bin),
            "--out-dir", str(rel_dir),
            "--signing-key", str(priv_key),
            "--cert", str(pub_cert),
        ],
        check=True,
        capture_output=True,
    )


@pytest.mark.skipif(os.name == "nt", reason="POSIX shell uninstall/reinstall checks require Linux/bash")
def test_safe_uninstall_preserves_user_secrets_env(tmp_path: Path):
    """F-01 regression test: safe uninstall must preserve ~/.config/cuprum/secrets.env."""
    rel_dir = tmp_path / "rel"
    home_dir = tmp_path / "home"
    ws = tmp_path / "ws"
    bin_dir = tmp_path / "bin"
    sysd_dir = tmp_path / "systemd"
    os_rel = tmp_path / "os-release"
    os_rel.write_text('ID=debian\nPRETTY_NAME="Debian 13"\nVERSION_ID="13"\n', encoding="utf-8")
    priv_key = tmp_path / "key.pem"
    pub_cert = tmp_path / "cert.pem"
    _build_signed_test_bundle(tmp_path, rel_dir, priv_key, pub_cert, version="0.1.0")

    cfg_dir = home_dir / ".config" / "cuprum"
    cfg_dir.mkdir(parents=True)
    secrets = cfg_dir / "secrets.env"
    secrets.write_text("CUPRUM_TEST_MASTER=keep_me\n", encoding="utf-8")

    env = {
        **os.environ,
        "HOME": str(home_dir),
        "CUPRUM_OS_RELEASE_PATH": str(os_rel),
        "CUPRUM_IGNORE_DISK_MIN": "1",
    }
    inst = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "install.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_dir),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages", "--skip-systemd", "--skip-doctor", "--non-interactive",
        ],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert inst.returncode == 0, inst.stderr
    assert (cfg_dir / "workspace_root").exists()

    uninst = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "uninstall.sh"),
            "--workspace", str(ws),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-systemd",
        ],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert uninst.returncode == 0, uninst.stderr
    assert secrets.exists()
    assert secrets.read_text(encoding="utf-8") == "CUPRUM_TEST_MASTER=keep_me\n"
    assert not (cfg_dir / "workspace_root").exists()


@pytest.mark.skipif(os.name == "nt", reason="POSIX shell uninstall/reinstall checks require Linux/bash")
def test_failed_upgrade_rolls_back_previous_binaries_and_config(tmp_path: Path):
    """F-04 regression test: failed upgrade must restore v1 binaries and installation.yaml."""
    rel_v1 = tmp_path / "rel_v1"
    rel_v2 = tmp_path / "rel_v2"
    home_dir = tmp_path / "home"
    ws = tmp_path / "ws"
    bin_dir = tmp_path / "bin"
    sysd_dir = tmp_path / "systemd"
    os_rel = tmp_path / "os-release"
    os_rel.write_text('ID=debian\nPRETTY_NAME="Debian 13"\nVERSION_ID="13"\n', encoding="utf-8")
    priv_key = tmp_path / "key.pem"
    pub_cert = tmp_path / "cert.pem"

    _build_signed_test_bundle(tmp_path, rel_v1, priv_key, pub_cert, version="1.0.0", cuprum_exit=0)
    _build_signed_test_bundle(tmp_path, rel_v2, priv_key, pub_cert, version="2.0.0", cuprum_exit=44)

    env = {
        **os.environ,
        "HOME": str(home_dir),
        "CUPRUM_OS_RELEASE_PATH": str(os_rel),
        "CUPRUM_IGNORE_DISK_MIN": "1",
    }
    inst1 = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "install.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_v1),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages", "--skip-systemd", "--skip-doctor", "--non-interactive",
        ],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert inst1.returncode == 0, inst1.stderr
    v1_sha = hashlib.sha256((bin_dir / "cuprum").read_bytes()).hexdigest()

    inst2 = subprocess.run(
        [
            "bash", str(DIST_DIR / "linux" / "install.sh"),
            "--workspace", str(ws),
            "--release-dir", str(rel_v2),
            "--cert", str(pub_cert),
            "--bin-dir", str(bin_dir),
            "--systemd-dir", str(sysd_dir),
            "--skip-packages", "--skip-systemd", "--repair", "--non-interactive",
        ],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert inst2.returncode != 0
    assert hashlib.sha256((bin_dir / "cuprum").read_bytes()).hexdigest() == v1_sha
    assert 'version: "1.0.0"' in (ws / "config" / "installation.yaml").read_text(encoding="utf-8")
