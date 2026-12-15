#!/usr/bin/env bash
set -euo pipefail

# Cuprum distribution-agnostic Linux workstation provisioner (Tier 1 & Tier 2 Linux hosts).
# Configures rootless Podman/Buildah/Skopeo, SQLite, isolated Python venv (/opt/cuprum/venv),
# and optional systemd units without assuming Debian-only host userspace.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="${CUPRUM_HOME:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
INSTALL_ROOT="${1:-${CUPRUM_WORKSPACE_ROOT:-/mnt/d/Electronics}}"
PACKAGES_ROOT="${2:-/mnt/d/Packages}"
PROJECTS_ROOT="${CUPRUM_PROJECTS_ROOT:-${INSTALL_ROOT}/projects}"
RESULTS_ROOT="${CUPRUM_RESULTS_ROOT:-${INSTALL_ROOT}/results}"
TARGET_USER="${SUDO_USER:-$(id -un)}"
OS_RELEASE_PATH="${CUPRUM_OS_RELEASE_PATH:-/etc/os-release}"

if [[ ! -r "${OS_RELEASE_PATH}" ]]; then
  echo "ERROR: Cannot read '${OS_RELEASE_PATH}'. Unsupported Linux environment." >&2
  exit 12
fi

DISTRO_ID="$(awk -F= '/^ID=/{gsub(/["'\'']/, "", $2); print tolower($2); exit}' "${OS_RELEASE_PATH}")"
DISTRO_LIKE="$(awk -F= '/^ID_LIKE=/{gsub(/["'\'']/, "", $2); print tolower($2); exit}' "${OS_RELEASE_PATH}")"
PRETTY_NAME="$(awk -F= '/^PRETTY_NAME=/{gsub(/["'\'']/, "", $2); print $2; exit}' "${OS_RELEASE_PATH}")"

if [[ "${DISTRO_ID}" == *"android"* || "${DISTRO_ID}" == *"chromeos"* || -e /system/build.prop || -f /etc/lsb-release && $(grep -qi "CHROMEOS" /etc/lsb-release 2>/dev/null && echo 1 || echo 0) == "1" ]]; then
  echo "ERROR: Unsupported Linux platform '${PRETTY_NAME:-$DISTRO_ID}' (Tier 3: Android/ChromeOS/embedded)." >&2
  exit 12
fi

run_priv() {
  if [[ "${EUID:-$(id -u)}" -eq 0 ]]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  else
    echo "ERROR: Root or sudo privileges are required to run '$*'." >&2
    exit 1
  fi
}

PKG_MGR=""
if command -v apt-get >/dev/null 2>&1 && [[ "${DISTRO_ID}" =~ ^(debian|ubuntu|linuxmint|pop|raspbian)$ || "${DISTRO_LIKE}" == *"debian"* || "${DISTRO_LIKE}" == *"ubuntu"* ]]; then
  PKG_MGR="apt"
elif command -v dnf >/dev/null 2>&1; then
  PKG_MGR="dnf"
elif command -v pacman >/dev/null 2>&1; then
  PKG_MGR="pacman"
elif command -v zypper >/dev/null 2>&1; then
  PKG_MGR="zypper"
elif command -v apk >/dev/null 2>&1; then
  PKG_MGR="apk"
elif command -v emerge >/dev/null 2>&1; then
  PKG_MGR="emerge"
fi

if [[ -z "${PKG_MGR}" ]]; then
  echo "ERROR: No verified supported host package manager found for '${PRETTY_NAME:-$DISTRO_ID}' (expected apt-get, dnf, pacman, zypper, apk, or emerge)." >&2
  exit 12
fi

echo "Cuprum Linux Provisioner: distro='${PRETTY_NAME:-$DISTRO_ID}' pkg_mgr='${PKG_MGR}' user='${TARGET_USER}'"

# Kernel capability preflight
if [[ -r /proc/sys/kernel/unprivileged_userns_clone ]] && [[ "$(cat /proc/sys/kernel/unprivileged_userns_clone 2>/dev/null || echo 1)" == "0" ]]; then
  echo "WARNING: unprivileged_userns_clone=0; rootless Podman requires user namespaces." >&2
fi

# Install ONLY shared host runtime dependencies using the verified distro adapter
case "${PKG_MGR}" in
  apt)
    mkdir -p "${PACKAGES_ROOT}/apt-cache/archives"
    run_priv apt-get update -qq
    run_priv env DEBIAN_FRONTEND=noninteractive apt-get \
      -o Dir::Cache::Archives="${PACKAGES_ROOT}/apt-cache/archives" \
      install -y --no-install-recommends \
      podman buildah skopeo uidmap slirp4netns fuse-overlayfs sqlite3 python3 python3-venv python3-pip git curl ca-certificates openssl
    ;;
  dnf)
    run_priv dnf install -y \
      podman buildah skopeo shadow-utils passt slirp4netns fuse-overlayfs sqlite python3 python3-pip git curl ca-certificates openssl
    ;;
  pacman)
    run_priv pacman -Sy --noconfirm --needed \
      podman buildah skopeo shadow passt slirp4netns fuse-overlayfs sqlite python python-pip git curl ca-certificates openssl
    ;;
  zypper)
    run_priv zypper --non-interactive install --no-recommends \
      podman buildah skopeo shadow passt slirp4netns fuse-overlayfs sqlite3 python3 python3-pip git curl ca-certificates openssl
    ;;
  apk)
    run_priv apk add --no-cache \
      podman buildah skopeo shadow shadow-uidmap slirp4netns fuse-overlayfs sqlite python3 py3-pip git curl ca-certificates openssl
    ;;
  emerge)
    run_priv emerge --noreplace --quiet \
      app-containers/podman app-containers/buildah app-containers/skopeo sys-apps/shadow app-containers/slirp4netns sys-fs/fuse-overlayfs dev-db/sqlite dev-lang/python dev-vcs/git net-misc/curl dev-libs/openssl
    ;;
esac

# Create non-root subuid/subgid mappings when missing
if [[ "${TARGET_USER}" != "root" ]]; then
  if ! grep -q "^${TARGET_USER}:" /etc/subuid 2>/dev/null; then
    echo "${TARGET_USER}:100000:65536" | run_priv tee -a /etc/subuid >/dev/null
  fi
  if ! grep -q "^${TARGET_USER}:" /etc/subgid 2>/dev/null; then
    echo "${TARGET_USER}:100000:65536" | run_priv tee -a /etc/subgid >/dev/null
  fi
fi

# Provision workspace directories
mkdir -p \
  "${INSTALL_ROOT}/bin" \
  "${INSTALL_ROOT}/registry/data" \
  "${INSTALL_ROOT}/backups" \
  "${INSTALL_ROOT}/cache" \
  "${INSTALL_ROOT}/logs" \
  "${INSTALL_ROOT}/metadata/sessions" \
  "${INSTALL_ROOT}/metadata/events" \
  "${INSTALL_ROOT}/containers/storage" \
  "${INSTALL_ROOT}/containers/runroot" \
  "${PROJECTS_ROOT}" \
  "${RESULTS_ROOT}"

# PEP 668 isolated Python venv at /opt/cuprum/venv (strictly virtual-env isolated)
run_priv mkdir -p /opt/cuprum "${PACKAGES_ROOT}/pip"
if [[ ! -x /opt/cuprum/venv/bin/python ]]; then
  run_priv python3 -m venv /opt/cuprum/venv
fi
if [[ -f "${REPO_ROOT}/dependencies/python-requirements.lock" ]]; then
  run_priv env PIP_CACHE_DIR="${PACKAGES_ROOT}/pip" /opt/cuprum/venv/bin/pip install --quiet --no-input -r "${REPO_ROOT}/dependencies/python-requirements.lock"
fi
if [[ -d "${REPO_ROOT}/interfaces/python" ]]; then
  run_priv env PIP_CACHE_DIR="${PACKAGES_ROOT}/pip" /opt/cuprum/venv/bin/pip install --quiet --no-deps -e "${REPO_ROOT}/interfaces/python"
fi

# Install systemd units ONLY when systemd is PID 1 (optional on non-systemd Linux)
if [[ "$(ps -p 1 -o comm= 2>/dev/null || true)" == "systemd" ]]; then
  if [[ -f "${REPO_ROOT}/installer/systemd/cuprum-version-check.service" ]]; then
    run_priv install -d -m 0755 /etc/systemd/system
    run_priv cp -f "${REPO_ROOT}/installer/systemd/cuprum-version-check.service" /etc/systemd/system/cuprum-version-check.service || true
    run_priv cp -f "${REPO_ROOT}/installer/systemd/cuprum-version-check.timer" /etc/systemd/system/cuprum-version-check.timer || true
  fi
  run_priv systemctl daemon-reload || true
else
  echo "INFO: PID 1 is not systemd ($(ps -p 1 -o comm= 2>/dev/null || echo unknown)); skipping systemd units. Use cron/foreground 'cuprumd' + 'cuprum update check --trigger cron'."
fi

echo "Cuprum Linux provisioning completed for '${PRETTY_NAME:-$DISTRO_ID}'."
