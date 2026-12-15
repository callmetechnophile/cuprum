#!/usr/bin/env bash
set -euo pipefail

# Non-destructive provisioning script for Cuprum inside native Debian 13 or Debian 13 WSL2.
# Usage: provision-debian13.sh <repo_root> [install_root] [packages_root] [target_user]

REPO_ROOT="${1:?Missing repo_root}"
INSTALL_ROOT="${CUPRUM_WORKSPACE_ROOT:-${2:-/mnt/d/Electronics}}"
PACKAGES_ROOT="${3:-/mnt/d/Packages}"
PROJECTS_ROOT="${CUPRUM_PROJECTS_ROOT:-${INSTALL_ROOT}/projects}"
RESULTS_ROOT="${CUPRUM_RESULTS_ROOT:-${INSTALL_ROOT}/results}"
TARGET_USER="${4:-${SUDO_USER:-$(whoami)}}"

SUDO_CMD=""
if [[ "${EUID}" -ne 0 ]]; then
  SUDO_CMD="sudo"
fi

run_priv() {
  if [[ -n "${SUDO_CMD}" ]]; then
    sudo "$@"
  else
    "$@"
  fi
}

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
IS_WSL2=0
if [[ -n "${WSL_DISTRO_NAME:-}" ]] || grep -qi "microsoft" /proc/version 2>/dev/null; then
  IS_WSL2=1
fi
echo "Detected Debian (${PRETTY_NAME:-unknown}) | WSL2=${IS_WSL2} | Target user: ${TARGET_USER}"

# Enable systemd only inside WSL2 without overwriting unrelated settings
if [[ "${IS_WSL2}" -eq 1 ]]; then
  run_priv mkdir -p /etc
  run_priv touch /etc/wsl.conf
  if ! grep -qE '^\s*systemd\s*=\s*true' /etc/wsl.conf; then
    if grep -qE '^\[boot\]' /etc/wsl.conf; then
      run_priv sed -i '/^\[boot\]/a systemd=true' /etc/wsl.conf
    else
      printf "\n[boot]\nsystemd=true\n" | run_priv tee -a /etc/wsl.conf >/dev/null
    fi
    echo "Configured /etc/wsl.conf for systemd=true preserving existing sections."
  fi
else
  echo "Native Debian detected; skipping WSL-specific configuration."
fi

mkdir -p \
  "${INSTALL_ROOT}" \
  "${PROJECTS_ROOT}" \
  "${RESULTS_ROOT}" \
  "${INSTALL_ROOT}/cache/rust-target-linux" \
  "${INSTALL_ROOT}/podman/storage" \
  "${INSTALL_ROOT}/registry" \
  "${INSTALL_ROOT}/backups" \
  "${INSTALL_ROOT}/containers" \
  "${INSTALL_ROOT}/metadata/sessions" \
  "${INSTALL_ROOT}/metadata/events" \
  "${INSTALL_ROOT}/metadata/tools" \
  "${INSTALL_ROOT}/metadata/containers" \
  "${INSTALL_ROOT}/logs" \
  "${INSTALL_ROOT}/bin" \
  "${PACKAGES_ROOT}/apt-cache/archives/partial" \
  "${PACKAGES_ROOT}/cargo-linux" \
  "${PACKAGES_ROOT}/rustup-linux" \
  "${PACKAGES_ROOT}/pip" \
  "${PACKAGES_ROOT}/uv" \
  "${PACKAGES_ROOT}/downloads"

# Ensure registry data is present in workspace registry without clobbering SQLite databases
cp -rf "${REPO_ROOT}/registry/." "${INSTALL_ROOT}/registry/"

run_priv mkdir -p /etc/cuprum /run/cuprum /etc/containers
cat <<EOF | run_priv tee /etc/cuprum/cuprum.yaml >/dev/null
install_root: ${INSTALL_ROOT}
projects_root: ${PROJECTS_ROOT}
results_root: ${RESULTS_ROOT}
packages_cache_root: ${PACKAGES_ROOT}
socket_path: /run/cuprum/cuprum.sock
registry_path: ${INSTALL_ROOT}/registry/data/electronics-tools.json
sqlite_path: ${INSTALL_ROOT}/registry/cuprum.sqlite
storage_budget_gb: 50
storage_warn_gb: 40
storage_critical_gb: 45
EOF

# Install Debian 13 common runtime prerequisites (without host compilers unless source build is needed)
export DEBIAN_FRONTEND=noninteractive
run_priv apt-get -o Dir::Cache::Archives="${PACKAGES_ROOT}/apt-cache/archives" update
run_priv apt-get -o Dir::Cache::Archives="${PACKAGES_ROOT}/apt-cache/archives" install -y --no-install-recommends \
  podman buildah skopeo uidmap passt slirp4netns fuse-overlayfs \
  sqlite3 python3 python3-venv python3-pip \
  git curl ca-certificates

# Configure rootless subuid/subgid for target user
if [[ "${TARGET_USER}" != "root" ]]; then
  grep -q "^${TARGET_USER}:" /etc/subuid 2>/dev/null || echo "${TARGET_USER}:100000:65536" | run_priv tee -a /etc/subuid >/dev/null
  grep -q "^${TARGET_USER}:" /etc/subgid 2>/dev/null || echo "${TARGET_USER}:100000:65536" | run_priv tee -a /etc/subgid >/dev/null
fi

# Configure Podman storage (native Linux overlay; avoid raw drvfs vfs which breaks rootless conmon)
sed "s|/mnt/d/Electronics|${INSTALL_ROOT}|g" \
  "${REPO_ROOT}/adapters/podman/storage.conf.template" | run_priv tee /etc/containers/storage.conf >/dev/null

# Verify Podman & Buildah as target user
podman --version
buildah --version
TARGET_UID="$(id -u "${TARGET_USER}")"
if [[ "${TARGET_USER}" != "root" ]] && [[ "$(ps -p 1 -o comm=)" == "systemd" ]]; then
  run_priv loginctl enable-linger "${TARGET_USER}" || true
  run_priv systemctl start "user@${TARGET_UID}.service" || true
fi
PODMAN_TEST_ENV=(-u XDG_RUNTIME_DIR -u TMPDIR)
if [[ -d "/run/user/${TARGET_UID}" ]]; then
  PODMAN_TEST_ENV=("XDG_RUNTIME_DIR=/run/user/${TARGET_UID}" "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/${TARGET_UID}/bus")
fi
runuser -u "${TARGET_USER}" -- env "${PODMAN_TEST_ENV[@]}" podman info >/dev/null

# Controlled Python venv inside Debian (PEP 668 isolated venv + locked requirements)
run_priv mkdir -p /opt/cuprum
if [[ ! -d /opt/cuprum/venv ]]; then
  run_priv python3 -m venv /opt/cuprum/venv
fi
export PIP_CACHE_DIR="${PACKAGES_ROOT}/pip"
run_priv env PIP_CACHE_DIR="${PACKAGES_ROOT}/pip" /opt/cuprum/venv/bin/pip install --upgrade pip
COMMON_LOCK_TMP="$(mktemp /tmp/cuprum-common-req-XXXXXX.txt)"
if [[ -f "${REPO_ROOT}/dependencies/python-requirements.lock" ]]; then
  awk '/^# \[COMMON_RUNTIME_VENV:/{flag=1;next}/^# \[POD_ISOLATED_ENVS\]/{flag=0}flag && !/^#/ && NF{sub(/[[:space:]]*#.*/,""); print}' \
    "${REPO_ROOT}/dependencies/python-requirements.lock" > "${COMMON_LOCK_TMP}"
fi
if [[ -s "${COMMON_LOCK_TMP}" ]]; then
  run_priv env PIP_CACHE_DIR="${PACKAGES_ROOT}/pip" /opt/cuprum/venv/bin/pip install -r "${COMMON_LOCK_TMP}"
fi
rm -f "${COMMON_LOCK_TMP}"
run_priv env PIP_CACHE_DIR="${PACKAGES_ROOT}/pip" /opt/cuprum/venv/bin/pip install -e "${REPO_ROOT}/interfaces/python"
run_priv rm -f /usr/local/bin/cuprum
run_priv ln -sf /opt/cuprum/venv/bin/colab /usr/local/bin/colab || true

# Install build toolchain + Rust only if building from source or prebuilt binaries are absent
if [[ "${CUPRUM_BUILD_FROM_SOURCE:-0}" == "1" ]] || { [[ ! -x "${INSTALL_ROOT}/bin/cuprumd" ]] && [[ ! -x /usr/local/bin/cuprumd ]]; }; then
  run_priv apt-get -o Dir::Cache::Archives="${PACKAGES_ROOT}/apt-cache/archives" install -y --no-install-recommends \
    gcc g++ make pkg-config
fi

# Install Rust via rustup strictly inside D:\Packages\{rustup-linux,cargo-linux} if absent and building from source
export RUSTUP_HOME="${PACKAGES_ROOT}/rustup-linux"
export CARGO_HOME="${PACKAGES_ROOT}/cargo-linux"
if [[ "${CUPRUM_BUILD_FROM_SOURCE:-0}" == "1" ]] || { [[ ! -x "${INSTALL_ROOT}/bin/cuprumd" ]] && [[ ! -x /usr/local/bin/cuprumd ]]; }; then
  if [[ ! -x "${CARGO_HOME}/bin/cargo" ]] && ! command -v cargo >/dev/null 2>&1; then
    echo "Installing Rust stable toolchain into RUSTUP_HOME=${RUSTUP_HOME} CARGO_HOME=${CARGO_HOME}..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | \
      RUSTUP_HOME="${RUSTUP_HOME}" CARGO_HOME="${CARGO_HOME}" sh -s -- -y --no-modify-path --profile minimal
  fi
fi
export PATH="${CARGO_HOME}/bin:${PATH}"

# Expose cargo/rustc/rustup on /usr/local/bin only when installed under CARGO_HOME
if [[ -x "${CARGO_HOME}/bin/cargo" ]]; then
  for rbin in cargo rustc rustup; do
    if [[ -x "${CARGO_HOME}/bin/${rbin}" ]]; then
      cat <<WRAP | run_priv tee "/usr/local/bin/${rbin}" >/dev/null
#!/usr/bin/env bash
export RUSTUP_HOME="${RUSTUP_HOME}"
export CARGO_HOME="${CARGO_HOME}"
exec "${CARGO_HOME}/bin/${rbin}" "\$@"
WRAP
      run_priv chmod 0755 "/usr/local/bin/${rbin}"
    fi
  done
fi

# Build & install authoritative Rust binaries cuprumd and cuprum CLI
if command -v cargo >/dev/null 2>&1; then
  (
    cd "${REPO_ROOT}/core/rust"
    CARGO_HOME="${CARGO_HOME}" \
    RUSTUP_HOME="${RUSTUP_HOME}" \
    CARGO_TARGET_DIR="${INSTALL_ROOT}/cache/rust-target-linux" \
    cargo build --release -p ipc-server --bin cuprumd -p cuprum-cli --bin cuprum
  )
  run_priv install -m 0755 "${INSTALL_ROOT}/cache/rust-target-linux/release/cuprumd" /usr/local/bin/cuprumd
  run_priv install -m 0755 "${INSTALL_ROOT}/cache/rust-target-linux/release/cuprum" /usr/local/bin/cuprum
  install -m 0755 "${INSTALL_ROOT}/cache/rust-target-linux/release/cuprumd" "${INSTALL_ROOT}/bin/cuprumd"
  install -m 0755 "${INSTALL_ROOT}/cache/rust-target-linux/release/cuprum" "${INSTALL_ROOT}/bin/cuprum"
elif [[ -x "${INSTALL_ROOT}/bin/cuprumd" ]] && [[ -x "${INSTALL_ROOT}/bin/cuprum" ]]; then
  run_priv install -m 0755 "${INSTALL_ROOT}/bin/cuprumd" /usr/local/bin/cuprumd
  run_priv install -m 0755 "${INSTALL_ROOT}/bin/cuprum" /usr/local/bin/cuprum
else
  echo "ERROR: cargo unavailable and no prebuilt cuprum/cuprumd found." >&2
  exit 1
fi

# System-wide profile exports so user gets CARGO_HOME/RUSTUP_HOME/PIP_CACHE_DIR/CUPRUM_HOME/workspace paths
cat <<EOF | run_priv tee /etc/profile.d/cuprum.sh >/dev/null
export CUPRUM_HOME="${REPO_ROOT}"
export CUPRUM_WORKSPACE_ROOT="${INSTALL_ROOT}"
export CUPRUM_PROJECTS_ROOT="${PROJECTS_ROOT}"
export CUPRUM_RESULTS_ROOT="${RESULTS_ROOT}"
export CARGO_HOME="${PACKAGES_ROOT}/cargo-linux"
export RUSTUP_HOME="${PACKAGES_ROOT}/rustup-linux"
export PIP_CACHE_DIR="${PACKAGES_ROOT}/pip"
export PATH="${PACKAGES_ROOT}/cargo-linux/bin:/opt/cuprum/venv/bin:\${PATH}"
EOF

# Install systemd unit for cuprumd running as target user (matches rootless Podman store)
cat <<EOF | run_priv tee /etc/systemd/system/cuprumd.service >/dev/null
[Unit]
Description=Cuprum Authoritative Rust Core Daemon
After=network.target

[Service]
Type=simple
User=${TARGET_USER}
Group=${TARGET_USER}
RuntimeDirectory=cuprum
RuntimeDirectoryMode=0775
Environment=CUPRUM_HOME=${REPO_ROOT}
Environment=CUPRUM_WORKSPACE_ROOT=${INSTALL_ROOT}
Environment=CUPRUM_PROJECTS_ROOT=${PROJECTS_ROOT}
Environment=CUPRUM_RESULTS_ROOT=${RESULTS_ROOT}
Environment=CUPRUM_REGISTRY_PATH=${INSTALL_ROOT}/registry/data/electronics-tools.json
Environment=CUPRUM_SQLITE_PATH=${INSTALL_ROOT}/registry/cuprum.sqlite
Environment=CUPRUM_SOCKET_PATH=/run/cuprum/cuprum.sock
ExecStart=/usr/local/bin/cuprumd
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

# Install 14-day metadata-only upstream version discovery service & timer
cat <<EOF | run_priv tee /etc/systemd/system/cuprum-version-check.service >/dev/null
[Unit]
Description=Cuprum metadata-only upstream version discovery
After=network-online.target cuprumd.service
Wants=network-online.target

[Service]
Type=oneshot
User=${TARGET_USER}
Group=${TARGET_USER}
Environment=CUPRUM_HOME=${REPO_ROOT}
Environment=CUPRUM_SOCKET_PATH=/run/cuprum/cuprum.sock
ExecStart=/usr/local/bin/cuprum update check --trigger systemd-timer --timeout 15
TimeoutStartSec=180
Nice=10

[Install]
WantedBy=multi-user.target
EOF

cat <<EOF | run_priv tee /etc/systemd/system/cuprum-version-check.timer >/dev/null
[Unit]
Description=Cuprum 14-day upstream version discovery timer (metadata only)

[Timer]
OnBootSec=5min
OnUnitActiveSec=14d
Persistent=true
RandomizedDelaySec=30min
Unit=cuprum-version-check.service

[Install]
WantedBy=timers.target
EOF

if [[ "$(ps -p 1 -o comm=)" == "systemd" ]] && [[ -x /usr/local/bin/cuprumd ]]; then
  if [[ "${TARGET_USER}" != "root" ]]; then
    run_priv loginctl enable-linger "${TARGET_USER}" || true
  fi
  run_priv systemctl daemon-reload
  run_priv systemctl enable --now cuprumd.service
  run_priv systemctl restart cuprumd.service
  run_priv systemctl enable --now cuprum-version-check.timer
  sleep 1
  systemctl status cuprumd.service --no-pager || true
  systemctl list-timers cuprum-version-check.timer --no-pager || true
  su - "${TARGET_USER}" -s /bin/bash -c 'CUPRUM_HOME="$1" exec /usr/local/bin/cuprum health' -- "${REPO_ROOT}"
fi

# Configure /opt/cuprum/venv via distribution-agnostic PEP 668 isolated virtual environment.
# For native or multi-distro Linux provisioning, use installer/provision-linux.sh.
if [[ "${CUPRUM_USE_GENERIC_PROVISIONER:-0}" == "1" ]]; then
  exec bash "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/provision-linux.sh" "$@"
fi

if [[ -f /etc/os-release ]] && ! grep -qiE '^ID="?debian"?' /etc/os-release; then
  exec bash "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/provision-linux.sh" "$@"
fi

echo "Cuprum Debian 13 WSL2 provisioning completed."
