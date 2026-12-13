# Common Dependency Audit Report

- **Total Registered Tools Audited:** 138
- **Verification Counts:** LICENSE RESTRICTED=3, PARTIALLY VERIFIED=32, VERIFIED=103
- **Target Execution OS:** Debian 13 (Trixie) inside WSL2 on Windows 11

## 1. Host Windows 11 Prerequisites
- Windows 11 (x64/ARM64) with hardware virtualization enabled
- Optional Windows Features: `Microsoft-Windows-Subsystem-Linux`, `VirtualMachinePlatform`
- PowerShell 5.1+ with Windows UAC Administrator elevation flow (`Start-Process -Verb RunAs` preserving args and exit code)
- Built-in .NET RSA-SHA256 X.509 cryptographic verification for signed release manifests

## 2. Common Debian 13 Foundation (`common-packages.yaml`)
Only packages needed by the Cuprum controller or shared rootless container stack are installed globally during initial setup. Heavy pod toolchains (`gcc`, `gfortran`, `clang`, `golang`, `default-jdk`, `nodejs`, `rust`) remain **pod-on-demand**:

| Package | Debian 13 Version | Role |
|---|---|---|
| `podman` | `5.4.2+ds1-2+b2` | Common Cuprum runtime / rootless container foundation |
| `buildah` | `1.39.3+ds1-1+b7` | Common Cuprum runtime / rootless container foundation |
| `skopeo` | `1.18.0+ds1-1+b5` | Common Cuprum runtime / rootless container foundation |
| `uidmap` | `1:4.17.4-2+deb13u1` | Common Cuprum runtime / rootless container foundation |
| `passt` | `0.0~git20250503.587980c-2+deb13u1` | Common Cuprum runtime / rootless container foundation |
| `slirp4netns` | `1.2.1-1.1` | Common Cuprum runtime / rootless container foundation |
| `fuse-overlayfs` | `1.14-1+b1` | Common Cuprum runtime / rootless container foundation |
| `sqlite3` | `3.46.1-7+deb13u2` | Common Cuprum runtime / rootless container foundation |
| `python3` | `3.13.5-1` | Common Cuprum runtime / rootless container foundation |
| `python3-venv` | `3.13.5-1` | Common Cuprum runtime / rootless container foundation |
| `python3-pip` | `25.1.1+dfsg-1` | Common Cuprum runtime / rootless container foundation |
| `git` | `1:2.47.3-0+deb13u1` | Common Cuprum runtime / rootless container foundation |
| `curl` | `8.14.1-2+deb13u7` | Common Cuprum runtime / rootless container foundation |
| `ca-certificates` | `20250419+deb13u1` | Common Cuprum runtime / rootless container foundation |

## 3. Isolated Common Python Runtime (`/opt/cuprum/venv`)
Uses Debian 13 `python3` (`3.13.5-1`) + `python3-venv` cleanly under `/opt/cuprum/venv`, obeying PEP 668 without system pip pollution:

- `jsonschema==4.26.0` (requires-python `>=3.10`)
- `pyyaml==6.0.4` (requires-python `>=3.10`)
- `google-auth==2.63.5` (requires-python `>=3.10`)
- `google-auth-oauthlib==1.5.0` (requires-python `>=3.10`)
- `google-api-python-client==2.204.1` (requires-python `>=3.10`)
- `google-colab-cli==0.8.1` (requires-python `>=3.12`)
- `pytest==9.2.0` (requires-python `>=3.10`)
