#!/usr/bin/env bash
set -euo pipefail

# Provisioning script for Cuprum inside Debian 13 (Trixie) Minimal WSL2.
# Usage: provision-debian13.sh <repo_wsl_root> <install_wsl_root> <packages_wsl_root>

REPO_ROOT="${1:?Missing repo_wsl_root}"
INSTALL_ROOT="${2:-/mnt/d/Electronics}"
PACKAGES_ROOT="${3:-/mnt/d/Packages}"

if [[ ! -f /etc/os-release ]]; then
  echo "ERROR: /etc/os-release not found; unsupported Linux distribution." >&2
  exit 1
fi

# Verify Debian 13 (trixie) or compatible Debian base
source /etc/os-release
if [[ "${ID:-}" != "debian" ]]; then
  echo "ERROR: Expected Debian distribution, detected ID=${ID:-unknown}." >&2
  exit 1
fi
echo "Detected Debian (${PRETTY_NAME:-unknown})."

# Enable systemd in WSL2 without overwriting unrelated settings
if [[ ! -f /etc/wsl.conf ]] || ! grep -q "systemd=true" /etc/wsl.conf; then
  sudo mkdir -p /etc
  printf "[boot]\nsystemd=true\n" | sudo tee /etc/wsl.conf >/dev/null
  echo "Configured /etc/wsl.conf for systemd=true (a WSL restart may be required if PID 1 is not systemd)."
fi

mkdir -p \
  "${INSTALL_ROOT}/projects" \
  "${INSTALL_ROOT}/cache" \
  "${INSTALL_ROOT}/podman/storage" \
  "${INSTALL_ROOT}/registry" \
  "${INSTALL_ROOT}/results" \
  "${INSTALL_ROOT}/logs" \
  "${INSTALL_ROOT}/bin" \
  "${PACKAGES_ROOT}/cargo" \
  "${PACKAGES_ROOT}/pip" \
  "${PACKAGES_ROOT}/uv"

sudo mkdir -p /etc/cuprum /run/cuprum /etc/containers
cat <<EOF | sudo tee /etc/cuprum/cuprum.yaml >/dev/null
install_root: ${INSTALL_ROOT}
packages_cache_root: ${PACKAGES_ROOT}
socket_path: /run/cuprum/cuprum.sock
registry_path: ${INSTALL_ROOT}/registry/data/electronics-tools.json
sqlite_path: ${INSTALL_ROOT}/registry/cuprum.sqlite
storage_budget_gb: 50
storage_warn_gb: 40
storage_critical_gb: 45
EOF

# Install Debian 13 prerequisites (Podman, Buildah, SQLite, Python, build deps)
export DEBIAN_FRONTEND=noninteractive
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  podman buildah uidmap slirp4netns fuse-overlayfs \
  sqlite3 python3 python3-venv python3-pip \
  git curl ca-certificates gcc pkg-config

# Configure rootless Podman storage under D:\Electronics\podman\storage
sed "s|/mnt/d/Electronics|${INSTALL_ROOT}|g" \
  "${REPO_ROOT}/adapters/podman/storage.conf.template" | sudo tee /etc/containers/storage.conf >/dev/null

# Verify Podman & Buildah
podman --version
buildah --version
podman info >/dev/null

# Controlled Python venv inside Debian (independent of Windows shims)
sudo mkdir -p /opt/cuprum
if [[ ! -d /opt/cuprum/venv ]]; then
  sudo python3 -m venv /opt/cuprum/venv
fi
sudo PIP_CACHE_DIR="${PACKAGES_ROOT}/pip" /opt/cuprum/venv/bin/pip install --upgrade pip
sudo PIP_CACHE_DIR="${PACKAGES_ROOT}/pip" /opt/cuprum/venv/bin/pip install -e "${REPO_ROOT}/interfaces/python"

# Build & install cuprumd if cargo is present
if command -v cargo >/dev/null 2>&1; then
  (cd "${REPO_ROOT}/core/rust" && CARGO_HOME="${PACKAGES_ROOT}/cargo" cargo build --release -p ipc-server --bin cuprumd)
  sudo install -m 0755 "${REPO_ROOT}/core/rust/target/release/cuprumd" /usr/local/bin/cuprumd
elif [[ -x "${INSTALL_ROOT}/bin/cuprumd" ]]; then
  sudo install -m 0755 "${INSTALL_ROOT}/bin/cuprumd" /usr/local/bin/cuprumd
else
  echo "WARNING: cargo not found in Debian and no prebuilt cuprumd at ${INSTALL_ROOT}/bin/cuprumd." >&2
fi

# Install systemd unit for cuprumd
cat <<EOF | sudo tee /etc/systemd/system/cuprumd.service >/dev/null
[Unit]
Description=Cuprum Authoritative Rust Core Daemon
After=network.target

[Service]
Type=simple
Environment=CUPRUM_HOME=${REPO_ROOT}
Environment=CUPRUM_REGISTRY_PATH=${INSTALL_ROOT}/registry/data/electronics-tools.json
Environment=CUPRUM_SQLITE_PATH=${INSTALL_ROOT}/registry/cuprum.sqlite
Environment=CUPRUM_SOCKET_PATH=/run/cuprum/cuprum.sock
ExecStart=/usr/local/bin/cuprumd
Restart=on-failure

[Install]
WantedBy=multi-user.target
EOF

if [[ "$(ps -p 1 -o comm=)" == "systemd" ]] && [[ -x /usr/local/bin/cuprumd ]]; then
  sudo systemctl daemon-reload
  sudo systemctl enable --now cuprumd.service
  sleep 1
  CUPRUM_HOME="${REPO_ROOT}" /opt/cuprum/venv/bin/python -m cli.main health
fi

echo "Cuprum Debian 13 WSL2 provisioning completed."
