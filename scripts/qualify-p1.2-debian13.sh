#!/usr/bin/env bash
set -Eeuo pipefail

# P1.2 native Debian 13 real-host qualification.
# This script is intentionally opt-in because the installer modifies host
# package state, /usr/local/bin, systemd units, and the user's Podman storage.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EVIDENCE_DIR="${CUPRUM_P12_EVIDENCE_DIR:-${HOME}/cuprum-p12-evidence}"
WORKSPACE="${CUPRUM_P12_WORKSPACE:-${HOME}/Cuprum-P12}"
RELEASE_DIR="${CUPRUM_P12_RELEASE_DIR:-${EVIDENCE_DIR}/release}"
SIGNING_DIR="${CUPRUM_P12_SIGNING_DIR:-${EVIDENCE_DIR}/signing}"
BIN_DIR="${CUPRUM_P12_BIN_DIR:-/usr/local/bin}"
SYSTEMD_DIR="${CUPRUM_P12_SYSTEMD_DIR:-/etc/systemd/system}"
EXECUTE_INSTALL=0
VERSION="0.1.2-p12"
PASS=0
FAIL=0

usage() {
  cat <<'EOF'
Usage: scripts/qualify-p1.2-debian13.sh [--execute-install] [--version VERSION]

Default mode is read-only preflight. --execute-install builds and signs a local
release bundle, then invokes the real Debian installer. This changes host
packages, /usr/local/bin, systemd units, and workspace configuration.
EOF
}

while (($#)); do
  case "$1" in
    --execute-install) EXECUTE_INSTALL=1; shift ;;
    --version) VERSION="${2:?missing version}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

log() { printf '[P1.2] %s\n' "$*"; }
die() { printf '[P1.2] FAIL: %s\n' "$*" >&2; exit 1; }
check() {
  local name="$1"; shift
  if "$@"; then
    printf 'PASS | %s\n' "$name" | tee -a "$EVIDENCE_DIR/checklist.txt"
    PASS=$((PASS + 1))
  else
    printf 'FAIL | %s\n' "$name" | tee -a "$EVIDENCE_DIR/checklist.txt"
    FAIL=$((FAIL + 1))
    return 1
  fi
}

mkdir -p "$EVIDENCE_DIR"
: > "$EVIDENCE_DIR/checklist.txt"
{
  date -Is
  cat /etc/os-release
  uname -a
  uname -m
  id
  df -h "$HOME"
  free -h
  podman --version
  buildah --version
  skopeo --version
  podman info
  systemctl --version
} >"$EVIDENCE_DIR/host-preflight.txt" 2>&1 || true

[[ "$(id -u)" -ne 0 ]] || die "Run as an ordinary user; rootless Podman is required."
. /etc/os-release
[[ "${ID:-}" == debian && "${VERSION_ID:-}" == 13 ]] || die "Expected native Debian 13; detected ${PRETTY_NAME:-unknown}."
[[ "$(uname -m)" == x86_64 ]] || die "This qualification script currently targets amd64 only."
command -v podman >/dev/null || die "Podman is not installed."
command -v buildah >/dev/null || die "Buildah is not installed."
command -v skopeo >/dev/null || die "Skopeo is not installed."
command -v systemctl >/dev/null || die "systemctl is unavailable."
[[ "$(ps -p 1 -o comm= | tr -d ' ')" == systemd ]] || die "PID 1 is not systemd."
[[ "$(podman info --format '{{.Host.Security.Rootless}}')" == true ]] || die "Podman is not running rootless."
df -Pk "$HOME" | awk 'NR==2 {exit !($4 >= 5242880)}' || die "Need at least 5 GiB free in the workspace filesystem."

log "Host preflight passed."
if ((EXECUTE_INSTALL == 0)); then
  log "Read-only mode. Re-run with --execute-install to perform the signed fresh installation."
  exit 0
fi

[[ ! -e "$WORKSPACE/config/installation.yaml" ]] || die "Workspace already contains installation.yaml; choose a fresh workspace."
[[ ! -e "$WORKSPACE/metadata/install-checkpoint.json" ]] || die "Workspace has an install checkpoint; choose a fresh workspace."
[[ -d "$ROOT/core/rust" ]] || die "Run this script from a Cuprum source checkout."

mkdir -p "$SIGNING_DIR" "$RELEASE_DIR"
chmod 700 "$SIGNING_DIR"
openssl req -x509 -newkey rsa:2048 -keyout "$SIGNING_DIR/test.key" \
  -out "$SIGNING_DIR/test.crt" -days 2 -nodes \
  -subj "/CN=Cuprum-P1.2-Qualification" \
  >"$EVIDENCE_DIR/signing.log" 2>&1
chmod 600 "$SIGNING_DIR/test.key"

log "Building release binaries."
cargo build --locked --release --manifest-path "$ROOT/core/rust/Cargo.toml" \
  -p ipc-server --bin cuprumd -p cuprum-cli --bin cuprum \
  2>&1 | tee "$EVIDENCE_DIR/build.log"

log "Packaging a locally signed qualification release."
bash "$ROOT/distribution/common/package-release.sh" \
  --version "$VERSION" --channel qualification \
  --amd64-bin-dir "$ROOT/core/rust/target/release" \
  --out-dir "$RELEASE_DIR" \
  --signing-key "$SIGNING_DIR/test.key" --cert "$SIGNING_DIR/test.crt" \
  2>&1 | tee "$EVIDENCE_DIR/package.log"

(
  cd "$RELEASE_DIR"
  sha256sum manifest.json manifest.json.sig cuprum-linux-amd64.tar.gz install.sh sbom.cdx.json
) > "$EVIDENCE_DIR/release/artifact-hashes.txt"

log "Running the full installer. Privileged host changes may require sudo."
CUPRUM_P12_WORKSPACE="$WORKSPACE" \
  bash "$ROOT/distribution/linux/install.sh" \
    --workspace "$WORKSPACE" \
    --release-dir "$RELEASE_DIR" \
    --cert "$SIGNING_DIR/test.crt" \
    --bin-dir "$BIN_DIR" \
    --systemd-dir "$SYSTEMD_DIR" \
    --non-interactive \
    2>&1 | tee "$EVIDENCE_DIR/installation.log"

[[ -x "$BIN_DIR/cuprum" && -x "$BIN_DIR/cuprumd" ]] || die "Installed binaries missing."
[[ -f "$WORKSPACE/config/installation.yaml" ]] || die "Installation configuration missing."
[[ -f "$WORKSPACE/registry/data/electronics-tools.json" ]] || die "Registry data missing."
[[ -f "$WORKSPACE/registry/cuprum.sqlite" ]] || die "SQLite database missing."
[[ ! -e "$WORKSPACE/metadata/install-checkpoint.json" ]] || die "Install checkpoint was not cleared."

"$BIN_DIR/cuprum" version > "$EVIDENCE_DIR/installation/version.txt" 2>&1
CUPRUM_WORKSPACE_ROOT="$WORKSPACE" "$BIN_DIR/cuprum" doctor \
  > "$EVIDENCE_DIR/installation/doctor.txt" 2>&1 || die "cuprum doctor failed."

systemctl is-enabled --quiet cuprumd.service || die "cuprumd.service is not enabled."
systemctl is-active --quiet cuprumd.service || {
  journalctl -u cuprumd.service -b --no-pager > "$EVIDENCE_DIR/daemon-journal.log" 2>&1 || true
  die "cuprumd.service is not active."
}
systemctl is-enabled --quiet cuprum-version-check.timer || die "Version-check timer is not enabled."
systemctl is-active --quiet cuprum-version-check.timer || die "Version-check timer is not active."
systemctl status cuprumd.service --no-pager > "$EVIDENCE_DIR/daemon-status.txt" 2>&1
journalctl -u cuprumd.service -b --no-pager > "$EVIDENCE_DIR/daemon-journal.log" 2>&1

[[ "$(podman info --format '{{.Host.Security.Rootless}}')" == true ]] || die "Rootless Podman regressed after installation."
podman run --rm --network=none --cap-drop=ALL \
  --security-opt=no-new-privileges docker.io/library/alpine:3.21 \
  sh -c 'id && echo CUPRUM_P12_PODMAN_SMOKE_PASS' \
  > "$EVIDENCE_DIR/podman-smoke.txt" 2>&1 || die "Rootless Podman smoke failed."
grep -q CUPRUM_P12_PODMAN_SMOKE_PASS "$EVIDENCE_DIR/podman-smoke.txt" || die "Podman smoke marker missing."

find "$WORKSPACE" -maxdepth 3 -type d | sort > "$EVIDENCE_DIR/workspace-tree.txt"
podman ps -a --no-trunc > "$EVIDENCE_DIR/podman-containers.txt"
podman images --no-trunc > "$EVIDENCE_DIR/podman-images.txt"

printf 'PASS | signed fresh installation completed\n' | tee -a "$EVIDENCE_DIR/checklist.txt"
PASS=$((PASS + 1))
cat > "$EVIDENCE_DIR/qualification-status.txt" <<EOF
P1.2 host installation gate: PASS
Host: Debian 13 amd64
Workspace: $WORKSPACE
Release: $VERSION (ephemeral qualification certificate)
Checks recorded: $PASS
Failures: $FAIL
Scope: signed fresh install, doctor, systemd daemon/timer, rootless Podman smoke.
Not covered: reboot, failure injection, full RTL job orchestration, production signing.
EOF
log "P1.2 installation gate passed. Evidence: $EVIDENCE_DIR"
