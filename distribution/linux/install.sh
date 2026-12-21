#!/usr/bin/env bash
set -euo pipefail

# Cuprum standalone Debian installer (`curl -fsSL ... | ...`).
# Must run cleanly as a standalone file without cloning the git repository.

REPO="${CUPRUM_RELEASE_REPO:-callmetechnophile/cuprum}"
RELEASE_BASE_URL="${CUPRUM_RELEASE_BASE_URL:-https://github.com/${REPO}/releases/latest/download}"
OS_RELEASE_PATH="${CUPRUM_OS_RELEASE_PATH:-/etc/os-release}"

WORKSPACE_ROOT="${CUPRUM_WORKSPACE_ROOT:-}"
RELEASE_DIR=""
RELEASE_VERSION=""
CERT_PATH="${CUPRUM_RELEASE_CERT:-}"
BIN_DIR="${CUPRUM_BIN_DIR:-/usr/local/bin}"
SYSTEMD_DIR="${CUPRUM_SYSTEMD_DIR:-/etc/systemd/system}"
NON_INTERACTIVE=0
SKIP_PACKAGES="${CUPRUM_SKIP_PACKAGES:-0}"
SKIP_SYSTEMD="${CUPRUM_SKIP_SYSTEMD:-0}"
SKIP_DOCTOR="${CUPRUM_SKIP_DOCTOR:-0}"
REPAIR_MODE=0
ALLOW_UNSIGNED_DEV=0
INSTALL_PROFILE="${CUPRUM_INSTALL_PROFILE:-workstation}"

# Optional pinned release signing certificate PEM (populated by release CI when signing key is configured).
PINNED_RELEASE_CERT_PEM="${CUPRUM_PINNED_RELEASE_CERT_PEM:-}"

usage() {
  cat <<'EOF'
Cuprum Debian Installer
Usage: ./install.sh [options]
  --workspace <path>     Workspace root directory inside Debian
  --release-dir <dir>    Use local signed release bundle directory instead of HTTPS download
  --version <ver>        Install specific release tag (e.g. 0.1.0) instead of latest
  --cert <path>          Trusted release verification X.509 PEM certificate
  --bin-dir <path>       Target binary directory (default: /usr/local/bin)
  --systemd-dir <path>   Target systemd unit directory (default: /etc/systemd/system)
  --non-interactive      Use defaults/flags without interactive prompts
  --repair               Resume or repair an interrupted/existing installation
  --skip-packages        Skip apt-get dependency installation
  --skip-systemd         Skip systemd service installation/reload
  --skip-doctor          Skip post-install cuprum doctor check
  --profile <name>       Deployment profile: workstation (default), hpc-client, hpc-controller, compute-node-agent
  --allow-unsigned-dev   DEVELOPMENT-ONLY: permit unsigned local release bundles (never use in production)
  -h, --help             Show this help message
EOF
  exit 0
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --workspace) WORKSPACE_ROOT="${2:?}"; shift 2 ;;
    --release-dir) RELEASE_DIR="${2:?}"; shift 2 ;;
    --version) RELEASE_VERSION="${2:?}"; shift 2 ;;
    --cert) CERT_PATH="${2:?}"; shift 2 ;;
    --bin-dir) BIN_DIR="${2:?}"; shift 2 ;;
    --systemd-dir) SYSTEMD_DIR="${2:?}"; shift 2 ;;
    --non-interactive) NON_INTERACTIVE=1; shift ;;
    --repair) REPAIR_MODE=1; shift ;;
    --skip-packages) SKIP_PACKAGES=1; shift ;;
    --skip-systemd) SKIP_SYSTEMD=1; shift ;;
    --skip-doctor) SKIP_DOCTOR=1; shift ;;
    --profile) INSTALL_PROFILE="${2:?}"; shift 2 ;;
    --allow-unsigned-dev) ALLOW_UNSIGNED_DEV=1; shift ;;
    -h|--help) usage ;;
    *)
      echo "ERROR: Unknown option '$1'" >&2
      exit 2
      ;;
  esac
done

run_priv() {
  if [[ "${EUID:-$(id -u)}" -eq 0 ]]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  else
    echo "ERROR: Elevated permissions needed for '$*' but neither root nor sudo is available." >&2
    exit 1
  fi
}

# 1. Detect distribution from /etc/os-release (distribution-agnostic Linux + Tier 3 block)
if [[ ! -f "${OS_RELEASE_PATH}" ]]; then
  echo "ERROR: Cannot read '${OS_RELEASE_PATH}'. Cuprum requires a supported Linux distribution." >&2
  exit 10
fi

# Safe key=value extraction from /etc/os-release (no arbitrary code `source`)
parse_os_release_field() {
  local key="$1"
  awk -F= -v k="$key" '$1 == k {
    val=$2;
    sub(/^[[:space:]]*"/, "", val);
    sub(/"[[:space:]]*$/, "", val);
    sub(/^[[:space:]]*\x27/, "", val);
    sub(/\x27[[:space:]]*$/, "", val);
    print val; exit
  }' "${OS_RELEASE_PATH}"
}
ID="$(parse_os_release_field ID | tr '[:upper:]' '[:lower:]')"
ID_LIKE="$(parse_os_release_field ID_LIKE | tr '[:upper:]' '[:lower:]')"
PRETTY_NAME="$(parse_os_release_field PRETTY_NAME)"
VERSION_ID="$(parse_os_release_field VERSION_ID)"
DISTRO_ID="${ID:-unknown}"

if [[ "${DISTRO_ID}" == *"android"* || "${DISTRO_ID}" == *"chromeos"* || "${PRETTY_NAME,,}" == *"android"* || "${PRETTY_NAME,,}" == *"chromeos"* || -e /system/build.prop ]]; then
  echo "ERROR: Unsupported Linux platform '${PRETTY_NAME:-${DISTRO_ID}}' (Android/ChromeOS/embedded are Tier 3 blocked)." >&2
  exit 11
fi

DISTRO_FAMILY="other"
case "${DISTRO_ID}" in
  debian|raspbian|ubuntu|linuxmint|pop) DISTRO_FAMILY="debian" ;;
  fedora) DISTRO_FAMILY="fedora" ;;
  rhel|rocky|almalinux|centos) DISTRO_FAMILY="rhel" ;;
  arch|manjaro|endeavouros) DISTRO_FAMILY="arch" ;;
  alpine) DISTRO_FAMILY="alpine" ;;
  gentoo) DISTRO_FAMILY="gentoo" ;;
  *)
    if [[ "${ID_LIKE}" == *"debian"* || "${ID_LIKE}" == *"ubuntu"* ]]; then
      DISTRO_FAMILY="debian"
    elif [[ "${ID_LIKE}" == *"fedora"* || "${ID_LIKE}" == *"rhel"* ]]; then
      DISTRO_FAMILY="rhel"
    elif [[ "${ID_LIKE}" == *"arch"* ]]; then
      DISTRO_FAMILY="arch"
    else
      echo "ERROR: Unsupported Linux distribution '${PRETTY_NAME:-${DISTRO_ID}}' (ID=${DISTRO_ID})." >&2
      exit 11
    fi
    ;;
esac

HOST_LIBC="glibc"
if [[ "${DISTRO_FAMILY}" == "alpine" ]] || ldd --version 2>&1 | grep -qi "musl"; then
  HOST_LIBC="musl"
fi

# 2. Check architecture (preserve distinct 32-bit & ARM ABI variants; never conflate arm/v6 into armel)
RAW_ARCH="$(uname -m)"
case "${RAW_ARCH}" in
  x86_64|amd64) ARCH="amd64" ;;
  aarch64|arm64) ARCH="arm64" ;;
  i386|i486|i586|i686|x86) ARCH="386" ;;
  armv7l|armv7|armhf) ARCH="armhf" ;;
  armv6l|armv6) ARCH="armv6" ;;
  armv5tel|armv5tejl|armv5l|armel) ARCH="armel" ;;
  *)
    echo "ERROR: Unsupported CPU architecture '${RAW_ARCH}'." >&2
    exit 12
    ;;
esac

echo "[1/9] Detected Linux '${PRETTY_NAME:-${DISTRO_ID}}' (id=${DISTRO_ID}, family=${DISTRO_FAMILY}, libc=${HOST_LIBC}) | Arch: ${ARCH}"

# 3. Resolve target non-root operator user & workspace path
TARGET_USER="${SUDO_USER:-$(id -un)}"
TARGET_HOME="${HOME}"
if [[ -n "${SUDO_USER:-}" && "${TARGET_USER}" != "root" ]] && command -v getent >/dev/null 2>&1; then
  RESOLVED_HOME="$(getent passwd "${TARGET_USER}" | cut -d: -f6 || true)"
  if [[ -n "${RESOLVED_HOME}" ]]; then
    TARGET_HOME="${RESOLVED_HOME}"
  fi
fi

DEFAULT_WS="${TARGET_HOME}/Cuprum"
if [[ -z "${WORKSPACE_ROOT}" ]]; then
  if [[ -f "${TARGET_HOME}/.config/cuprum/workspace_root" ]]; then
    DEFAULT_WS="$(cat "${TARGET_HOME}/.config/cuprum/workspace_root")"
  elif grep -qi "microsoft" /proc/version 2>/dev/null && [[ -d "/mnt/d" ]]; then
    DEFAULT_WS="/mnt/d/Electronics"
  fi
  if [[ "${NON_INTERACTIVE}" -eq 0 && -t 0 ]]; then
    printf "Enter Cuprum workspace directory [%s]: " "${DEFAULT_WS}"
    read -r user_ws
    WORKSPACE_ROOT="${user_ws:-${DEFAULT_WS}}"
  else
    WORKSPACE_ROOT="${DEFAULT_WS}"
  fi
fi

# Detect existing installation / checkpoint
CONFIG_DIR="${WORKSPACE_ROOT}/config"
INSTALL_YAML="${CONFIG_DIR}/installation.yaml"
CHECKPOINT_FILE="${WORKSPACE_ROOT}/metadata/install-checkpoint.json"
EXISTING_MODE="fresh"
if [[ -f "${INSTALL_YAML}" ]]; then
  EXISTING_MODE="upgrade_or_repair"
  echo "[2/9] Detected existing Cuprum workspace at '${WORKSPACE_ROOT}'."
elif [[ -f "${CHECKPOINT_FILE}" ]]; then
  EXISTING_MODE="recover_interrupted"
  echo "[2/9] Detected incomplete installation checkpoint at '${CHECKPOINT_FILE}'; recovering..."
else
  echo "[2/9] Preparing fresh installation at '${WORKSPACE_ROOT}'."
fi
if [[ "${REPAIR_MODE}" -eq 1 ]]; then
  EXISTING_MODE="repair"
fi

# 4. Check available storage (>= 500 MB recommended unless existing test workspace)
mkdir -p "${WORKSPACE_ROOT}/metadata" "${CONFIG_DIR}"
AVAIL_KB="$(df -Pk "${WORKSPACE_ROOT}" | awk 'NR==2 {print $4}')"
if [[ -n "${AVAIL_KB}" && "${AVAIL_KB}" -lt 512000 && "${CUPRUM_IGNORE_DISK_MIN:-0}" != "1" ]]; then
  echo "ERROR: Insufficient free disk space under '${WORKSPACE_ROOT}' (${AVAIL_KB} KB available; require >= 512000 KB)." >&2
  exit 13
fi

write_checkpoint() {
  local stage="$1"
  cat > "${CHECKPOINT_FILE}" <<EOF
{"stage":"${stage}","workspace":"${WORKSPACE_ROOT}","arch":"${ARCH}","mode":"${EXISTING_MODE}","updated_at":"$(date -u +"%Y-%m-%dT%H:%M:%SZ")"}
EOF
}

write_checkpoint "workspace_verified"

# 5. Acquire & cryptographically verify release archive (fail-closed)
WORK_TMP="$(mktemp -d)"
UPGRADE_ACTIVE=0
INSTALL_COMPLETED=0
ROLLBACK_DIR="${WORK_TMP}/rollback"

cleanup_and_rollback() {
  local exit_code=$?
  if [[ "${exit_code}" -ne 0 && "${INSTALL_COMPLETED}" -eq 0 && "${UPGRADE_ACTIVE}" -eq 1 && -d "${ROLLBACK_DIR}" ]]; then
    echo "WARNING: Upgrade/repair failed (exit ${exit_code}); rolling back to pre-upgrade state..." >&2
    if [[ -d "${ROLLBACK_DIR}/bin_dir" ]]; then
      for b in cuprum cuprumd; do
        if [[ -f "${ROLLBACK_DIR}/bin_dir/${b}" ]]; then
          if [[ -w "${BIN_DIR}" ]]; then
            install -m 0755 "${ROLLBACK_DIR}/bin_dir/${b}" "${BIN_DIR}/${b}" || true
          else
            run_priv install -m 0755 "${ROLLBACK_DIR}/bin_dir/${b}" "${BIN_DIR}/${b}" || true
          fi
        fi
      done
    fi
    if [[ -d "${ROLLBACK_DIR}/ws_bin" ]]; then
      mkdir -p "${WORKSPACE_ROOT}/bin"
      cp -a "${ROLLBACK_DIR}/ws_bin/." "${WORKSPACE_ROOT}/bin/" || true
    fi
    if [[ -f "${ROLLBACK_DIR}/installation.yaml" ]]; then
      mkdir -p "${CONFIG_DIR}"
      cp -a "${ROLLBACK_DIR}/installation.yaml" "${INSTALL_YAML}" || true
    fi
    if [[ -d "${ROLLBACK_DIR}/systemd" ]]; then
      for u in cuprumd.service cuprum-version-check.service cuprum-version-check.timer; do
        if [[ -f "${ROLLBACK_DIR}/systemd/${u}" ]]; then
          if [[ -w "${SYSTEMD_DIR}" ]]; then
            install -m 0644 "${ROLLBACK_DIR}/systemd/${u}" "${SYSTEMD_DIR}/${u}" || true
          elif [[ "${SKIP_SYSTEMD}" -eq 0 ]]; then
            run_priv install -m 0644 "${ROLLBACK_DIR}/systemd/${u}" "${SYSTEMD_DIR}/${u}" || true
          fi
        fi
      done
      if [[ "${SKIP_SYSTEMD}" -eq 0 && "$(ps -p 1 -o comm= 2>/dev/null || true)" == "systemd" ]]; then
        run_priv systemctl daemon-reload || true
        run_priv systemctl restart cuprumd.service || true
      fi
    fi
    echo "Rollback completed cleanly; previous installation preserved." >&2
  fi
  rm -rf "${WORK_TMP}"
}
trap cleanup_and_rollback EXIT

if [[ "${ALLOW_UNSIGNED_DEV}" -eq 0 ]]; then
  if [[ -z "${CERT_PATH}" && -n "${PINNED_RELEASE_CERT_PEM}" ]]; then
    CERT_PATH="${WORK_TMP}/pinned-release-cert.pem"
    printf '%s\n' "${PINNED_RELEASE_CERT_PEM}" > "${CERT_PATH}"
  fi

  if [[ -z "${CERT_PATH}" || ! -f "${CERT_PATH}" ]]; then
    echo "SECURITY ERROR: Trusted release verification certificate is missing." >&2
    echo "Pass --cert <trusted-release-cert.pem> or set CUPRUM_RELEASE_CERT. Refusing unauthenticated binary download." >&2
    exit 20
  fi
else
  echo "WARNING: DEVELOPMENT-ONLY UNSIGNED INSTALL REQUESTED (--allow-unsigned-dev)." >&2
fi

MANIFEST_PATH="${WORK_TMP}/manifest.json"
MANIFEST_SIG="${WORK_TMP}/manifest.json.sig"
ARTIFACT_NAME="cuprum-linux-${ARCH}.tar.gz"
ARTIFACT_PATH="${WORK_TMP}/${ARTIFACT_NAME}"
COSIGN_BUNDLE_PATH="${WORK_TMP}/${ARTIFACT_NAME}.sigstore.json"

if [[ -n "${RELEASE_DIR}" ]]; then
  echo "[3/9] Loading release bundle from '${RELEASE_DIR}'..."
  cp "${RELEASE_DIR}/manifest.json" "${MANIFEST_PATH}"
  if [[ -f "${RELEASE_DIR}/manifest.json.sig" ]]; then
    cp "${RELEASE_DIR}/manifest.json.sig" "${MANIFEST_SIG}"
  fi
  if [[ -f "${RELEASE_DIR}/${ARTIFACT_NAME}.sigstore.json" ]]; then
    cp "${RELEASE_DIR}/${ARTIFACT_NAME}.sigstore.json" "${COSIGN_BUNDLE_PATH}"
  fi
  cp "${RELEASE_DIR}/${ARTIFACT_NAME}" "${ARTIFACT_PATH}"
else
  BASE_URL="${RELEASE_BASE_URL}"
  if [[ -n "${RELEASE_VERSION}" ]]; then
    BASE_URL="https://github.com/${REPO}/releases/download/v${RELEASE_VERSION#v}"
  fi
  echo "[3/9] Downloading signed manifest & release from '${BASE_URL}'..."
  curl -fsSL --proto '=https' --tlsv1.2 "${BASE_URL}/manifest.json" -o "${MANIFEST_PATH}"
  if [[ "${ALLOW_UNSIGNED_DEV}" -eq 0 ]]; then
    curl -fsSL --proto '=https' --tlsv1.2 "${BASE_URL}/manifest.json.sig" -o "${MANIFEST_SIG}"
  fi
  curl -fsSL --proto '=https' --tlsv1.2 "${BASE_URL}/${ARTIFACT_NAME}" -o "${ARTIFACT_PATH}"
fi

echo "[4/9] Verifying cryptographic signature, signing identity, and SHA-256 checksum..."
if [[ "${ALLOW_UNSIGNED_DEV}" -eq 0 ]]; then
  if [[ ! -f "${MANIFEST_SIG}" ]]; then
    echo "SECURITY ERROR: Release signature '${MANIFEST_SIG}' is missing." >&2
    exit 21
  fi
  PUBKEY_TMP="${WORK_TMP}/pubkey.pem"
  if ! openssl x509 -in "${CERT_PATH}" -pubkey -noout > "${PUBKEY_TMP}" 2>/dev/null; then
    cp "${CERT_PATH}" "${PUBKEY_TMP}"
  fi

  if ! openssl dgst -sha256 -verify "${PUBKEY_TMP}" -signature "${MANIFEST_SIG}" "${MANIFEST_PATH}" >/dev/null 2>&1; then
    echo "SECURITY ERROR: Manifest signature verification FAILED. Refusing to extract or execute release binaries." >&2
    exit 21
  fi

  if [[ -f "${COSIGN_BUNDLE_PATH}" ]] && command -v cosign >/dev/null 2>&1; then
    cosign verify-blob \
      --bundle "${COSIGN_BUNDLE_PATH}" \
      --certificate-identity-regexp '^https://github\.com/callmetechnophile/cuprum/\.github/workflows/release\.yml@refs/tags/v.*$' \
      --certificate-oidc-issuer 'https://token.actions.githubusercontent.com' \
      "${ARTIFACT_PATH}" >/dev/null
  fi
fi

RELEASE_VER=""
EXPECTED_SHA=""
EXPECTED_FILE=""
EXPECTED_SIZE=""
MANIFEST_ARCH=""
MANIFEST_ISSUER=""
if command -v python3 >/dev/null 2>&1; then
  parsed="$(python3 -c '
import json, sys
d = json.load(open(sys.argv[1], "r", encoding="utf-8"))
a = (d.get("artifacts") or {}).get(sys.argv[2])
if not a: sys.exit(1)
signing = d.get("signing") or {}
print(d.get("version", "0.1.0"))
print(a.get("filename", ""))
print(a.get("sha256", ""))
print(a.get("size_bytes", ""))
print(a.get("architecture", ""))
print(signing.get("oidc_issuer", ""))
' "${MANIFEST_PATH}" "${ARCH}" 2>/dev/null || true)"
  RELEASE_VER="$(printf '%s\n' "${parsed}" | sed -n '1p')"
  EXPECTED_FILE="$(printf '%s\n' "${parsed}" | sed -n '2p')"
  EXPECTED_SHA="$(printf '%s\n' "${parsed}" | sed -n '3p')"
  EXPECTED_SIZE="$(printf '%s\n' "${parsed}" | sed -n '4p')"
  MANIFEST_ARCH="$(printf '%s\n' "${parsed}" | sed -n '5p')"
  MANIFEST_ISSUER="$(printf '%s\n' "${parsed}" | sed -n '6p')"
else
  RELEASE_VER="$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "${MANIFEST_PATH}" | head -n 1)"
  block="$(awk -v arch="\"${ARCH}\"" '$0 ~ arch "[[:space:]]*:[[:space:]]*\\{" {b=1;next} b && /\}/ {b=0} b {print}' "${MANIFEST_PATH}")"
  EXPECTED_FILE="$(printf '%s\n' "${block}" | sed -n 's/.*"filename"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  EXPECTED_SHA="$(printf '%s\n' "${block}" | sed -n 's/.*"sha256"[[:space:]]*:[[:space:]]*"\([a-f0-9]\{64\}\)".*/\1/p' | head -n 1)"
  EXPECTED_SIZE="$(printf '%s\n' "${block}" | sed -n 's/.*"size_bytes"[[:space:]]*:[[:space:]]*\([0-9]*\).*/\1/p' | head -n 1)"
  MANIFEST_ARCH="$(printf '%s\n' "${block}" | sed -n 's/.*"architecture"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
fi

if [[ -z "${EXPECTED_SHA}" || "${EXPECTED_FILE}" != "${ARTIFACT_NAME}" ]]; then
  echo "SECURITY ERROR: Authenticated manifest missing valid entry for '${ARTIFACT_NAME}'." >&2
  exit 22
fi
if [[ -n "${MANIFEST_ARCH}" && "${MANIFEST_ARCH}" != "${ARCH}" ]]; then
  echo "SECURITY ERROR: Manifest artifact arch '${MANIFEST_ARCH}' != host '${ARCH}'." >&2
  exit 22
fi
if [[ -n "${RELEASE_VERSION}" && "${RELEASE_VER#v}" != "${RELEASE_VERSION#v}" ]]; then
  echo "SECURITY ERROR: Release version '${RELEASE_VER}' != requested '${RELEASE_VERSION#v}'." >&2
  exit 22
fi
if [[ "${ALLOW_UNSIGNED_DEV}" -eq 0 && -n "${MANIFEST_ISSUER}" && "${MANIFEST_ISSUER}" != "https://token.actions.githubusercontent.com" ]]; then
  echo "SECURITY ERROR: Unexpected release signing issuer '${MANIFEST_ISSUER}'." >&2
  exit 21
fi
ACTUAL_SHA="$(sha256sum "${ARTIFACT_PATH}" | awk '{print $1}')"
if [[ "${ACTUAL_SHA}" != "${EXPECTED_SHA}" ]]; then
  echo "SECURITY ERROR: Checksum mismatch for '${ARTIFACT_NAME}' (expected ${EXPECTED_SHA}, got ${ACTUAL_SHA})." >&2
  exit 23
fi
if [[ -n "${EXPECTED_SIZE}" ]]; then
  ACTUAL_SIZE="$(wc -c < "${ARTIFACT_PATH}" | tr -d '[:space:]')"
  if [[ "${ACTUAL_SIZE}" != "${EXPECTED_SIZE}" ]]; then
    echo "SECURITY ERROR: Checksum / size mismatch for '${ARTIFACT_NAME}' (expected ${EXPECTED_SIZE} bytes, got ${ACTUAL_SIZE})." >&2
    exit 23
  fi
fi
write_checkpoint "release_verified"

# 6. Install Linux runtime dependencies (rootless Podman, Buildah, Skopeo, SQLite, OpenSSL, curl) via scoped sudo
if [[ "${SKIP_PACKAGES}" -eq 0 ]]; then
  echo "[5/9] Installing Linux runtime dependencies (podman, buildah, sqlite, uidmap, fuse-overlayfs)..."
  if command -v apt-get >/dev/null 2>&1; then
    run_priv apt-get update -qq
    run_priv env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      podman buildah skopeo uidmap passt slirp4netns fuse-overlayfs sqlite3 curl ca-certificates openssl
  elif command -v dnf >/dev/null 2>&1; then
    run_priv dnf install -y \
      podman buildah skopeo shadow-utils passt slirp4netns fuse-overlayfs sqlite curl ca-certificates openssl
  elif command -v pacman >/dev/null 2>&1; then
    run_priv pacman -Sy --noconfirm --needed \
      podman buildah skopeo shadow passt slirp4netns fuse-overlayfs sqlite curl ca-certificates openssl
  elif command -v apk >/dev/null 2>&1; then
    run_priv apk add --no-cache \
      podman buildah skopeo shadow shadow-uidmap slirp4netns fuse-overlayfs sqlite curl ca-certificates openssl
  elif command -v emerge >/dev/null 2>&1; then
    run_priv emerge --noreplace --quiet \
      app-containers/podman app-containers/buildah app-containers/skopeo sys-apps/shadow app-containers/slirp4netns sys-fs/fuse-overlayfs dev-db/sqlite net-misc/curl dev-libs/openssl
  else
    echo "ERROR: No supported package manager found (expected apt-get, dnf, pacman, apk, or emerge)." >&2
    exit 12
  fi
fi
write_checkpoint "dependencies_installed"

# 7. Configure rootless Podman storage inside chosen workspace
echo "[6/9] Configuring rootless Podman and Buildah..."
mkdir -p \
  "${WORKSPACE_ROOT}/projects" \
  "${WORKSPACE_ROOT}/registry" \
  "${WORKSPACE_ROOT}/metadata/sessions" \
  "${WORKSPACE_ROOT}/metadata/events" \
  "${WORKSPACE_ROOT}/metadata/tools" \
  "${WORKSPACE_ROOT}/metadata/containers" \
  "${WORKSPACE_ROOT}/backups" \
  "${WORKSPACE_ROOT}/cache" \
  "${WORKSPACE_ROOT}/logs" \
  "${WORKSPACE_ROOT}/results" \
  "${WORKSPACE_ROOT}/containers/storage" \
  "${WORKSPACE_ROOT}/containers/runroot" \
  "${TARGET_HOME}/.config/containers" \
  "${TARGET_HOME}/.config/cuprum"

if [[ "${WORKSPACE_ROOT}" != /mnt/* ]]; then
  cat > "${TARGET_HOME}/.config/containers/storage.conf" <<EOF
[storage]
driver = "overlay"
runroot = "${WORKSPACE_ROOT}/containers/runroot"
graphroot = "${WORKSPACE_ROOT}/containers/storage"

[storage.options.overlay]
mount_program = "/usr/bin/fuse-overlayfs"
EOF
fi
printf '%s' "${WORKSPACE_ROOT}" > "${TARGET_HOME}/.config/cuprum/workspace_root"
if [[ "${EUID:-$(id -u)}" -eq 0 && "${TARGET_USER}" != "root" ]]; then
  chown -R "${TARGET_USER}:" "${TARGET_HOME}/.config/cuprum" "${TARGET_HOME}/.config/containers" 2>/dev/null || true
fi
write_checkpoint "runtime_configured"

# 8. Snapshot pre-upgrade state for automatic rollback if upgrading/repairing
if [[ -f "${INSTALL_YAML}" || -x "${BIN_DIR}/cuprum" ]]; then
  UPGRADE_ACTIVE=1
  PRE_UP_BAK="${WORKSPACE_ROOT}/backups/pre-upgrade-$(date -u +%Y%m%dT%H%M%SZ)"
  mkdir -p "${ROLLBACK_DIR}/bin_dir" "${ROLLBACK_DIR}/ws_bin" "${ROLLBACK_DIR}/systemd" "${PRE_UP_BAK}"
  for b in cuprum cuprumd; do
    [[ -f "${BIN_DIR}/${b}" ]] && cp -a "${BIN_DIR}/${b}" "${ROLLBACK_DIR}/bin_dir/${b}" && cp -a "${BIN_DIR}/${b}" "${PRE_UP_BAK}/${b}"
  done
  if [[ -d "${WORKSPACE_ROOT}/bin" ]]; then
    cp -a "${WORKSPACE_ROOT}/bin/." "${ROLLBACK_DIR}/ws_bin/" 2>/dev/null || true
  fi
  if [[ -f "${INSTALL_YAML}" ]]; then
    cp -a "${INSTALL_YAML}" "${ROLLBACK_DIR}/installation.yaml"
    cp -a "${INSTALL_YAML}" "${PRE_UP_BAK}/installation.yaml"
  fi
  for u in cuprumd.service cuprum-version-check.service cuprum-version-check.timer; do
    if [[ -f "${SYSTEMD_DIR}/${u}" ]]; then
      cp -a "${SYSTEMD_DIR}/${u}" "${ROLLBACK_DIR}/systemd/${u}"
      cp -a "${SYSTEMD_DIR}/${u}" "${PRE_UP_BAK}/${u}"
    fi
  done
fi

# Extract & install verified binaries and registry files
echo "[7/9] Installing Cuprum ${RELEASE_VER} binaries & registry into workspace..."
EXTRACT_DIR="${WORK_TMP}/extracted"
mkdir -p "${EXTRACT_DIR}"
tar -xzf "${ARTIFACT_PATH}" -C "${EXTRACT_DIR}"

PAYLOAD_ROOT="${EXTRACT_DIR}/cuprum"
if [[ ! -x "${PAYLOAD_ROOT}/bin/cuprum" || ! -x "${PAYLOAD_ROOT}/bin/cuprumd" ]]; then
  echo "ERROR: Verified archive missing 'cuprum/bin/cuprum' or 'cuprum/bin/cuprumd'." >&2
  exit 24
fi

if { [[ -d "${BIN_DIR}" ]] && [[ -w "${BIN_DIR}" ]]; } || { [[ ! -e "${BIN_DIR}" ]] && mkdir -p "${BIN_DIR}" 2>/dev/null; }; then
  install -m 0755 "${PAYLOAD_ROOT}/bin/cuprum" "${BIN_DIR}/cuprum"
  install -m 0755 "${PAYLOAD_ROOT}/bin/cuprumd" "${BIN_DIR}/cuprumd"
else
  run_priv install -d -m 0755 "${BIN_DIR}"
  run_priv install -m 0755 "${PAYLOAD_ROOT}/bin/cuprum" "${BIN_DIR}/cuprum"
  run_priv install -m 0755 "${PAYLOAD_ROOT}/bin/cuprumd" "${BIN_DIR}/cuprumd"
fi

# Preserve any existing sqlite database while updating schema/catalog manifests cleanly
cp -r "${PAYLOAD_ROOT}/registry/"* "${WORKSPACE_ROOT}/registry/"
mkdir -p "${WORKSPACE_ROOT}/bin"
install -m 0755 "${PAYLOAD_ROOT}/bin/cuprum" "${WORKSPACE_ROOT}/bin/cuprum"
install -m 0755 "${PAYLOAD_ROOT}/bin/cuprumd" "${WORKSPACE_ROOT}/bin/cuprumd"
write_checkpoint "binaries_installed"

# 9. Copy runtime adapters & environments when included in release tarball
if [[ -d "${PAYLOAD_ROOT}/adapters" ]]; then
  rm -rf "${WORKSPACE_ROOT}/adapters"
  cp -r "${PAYLOAD_ROOT}/adapters" "${WORKSPACE_ROOT}/adapters"
fi
if [[ -d "${PAYLOAD_ROOT}/interfaces/python" ]]; then
  mkdir -p "${WORKSPACE_ROOT}/interfaces"
  rm -rf "${WORKSPACE_ROOT}/interfaces/python"
  cp -r "${PAYLOAD_ROOT}/interfaces/python" "${WORKSPACE_ROOT}/interfaces/python"
fi
if [[ -d "${PAYLOAD_ROOT}/environments" ]]; then
  rm -rf "${WORKSPACE_ROOT}/environments"
  cp -r "${PAYLOAD_ROOT}/environments" "${WORKSPACE_ROOT}/environments"
fi
if [[ -d "${PAYLOAD_ROOT}/dependencies" ]]; then
  rm -rf "${WORKSPACE_ROOT}/dependencies"
  cp -r "${PAYLOAD_ROOT}/dependencies" "${WORKSPACE_ROOT}/dependencies"
fi
if [[ -d "${PAYLOAD_ROOT}/reports" ]]; then
  mkdir -p "${WORKSPACE_ROOT}/reports"
  cp -r "${PAYLOAD_ROOT}/reports/"* "${WORKSPACE_ROOT}/reports/"
fi

# 10. Generate dynamic installation configuration YAML
cat > "${INSTALL_YAML}" <<EOF
installation:
  version: "${RELEASE_VER}"
  profile: "${INSTALL_PROFILE}"
  platform: "${DISTRO_ID:-linux}"
  distro_family: "${DISTRO_FAMILY:-unknown}"
  libc: "${HOST_LIBC:-glibc}"
  architecture: ${ARCH}

  workspace:
    root: "${WORKSPACE_ROOT}"
    projects: "${WORKSPACE_ROOT}/projects"
    registry: "${WORKSPACE_ROOT}/registry"
    metadata: "${WORKSPACE_ROOT}/metadata"
    backups: "${WORKSPACE_ROOT}/backups"
    cache: "${WORKSPACE_ROOT}/cache"

  runtime:
    container_engine: podman
    image_builder: buildah
    rootless: true

  updates:
    application_updates: notify_only
    tool_version_discovery_days: 14
    tool_updates: user_authorized
EOF

case "${INSTALL_PROFILE}" in
  workstation|hpc-client|hpc-controller|compute-node-agent)
    mkdir -p "${WORKSPACE_ROOT}/config"
    printf 'CUPRUM_DEPLOYMENT_PROFILE=%s\n' "${INSTALL_PROFILE}" > "${WORKSPACE_ROOT}/config/deployment-profile.conf"
    ;;
  *)
    echo "ERROR: Unsupported --profile '${INSTALL_PROFILE}' (expected workstation|hpc-client|hpc-controller|compute-node-agent)." >&2
    exit 2
    ;;
esac
if [[ "${SKIP_SYSTEMD}" -eq 0 ]]; then
  echo "[8/9] Configuring systemd units in '${SYSTEMD_DIR}'..."
  SVC_TMP="${WORK_TMP}/cuprumd.service"
  VER_SVC_TMP="${WORK_TMP}/cuprum-version-check.service"
  VER_TMR_TMP="${WORK_TMP}/cuprum-version-check.timer"

  cat > "${SVC_TMP}" <<EOF
[Unit]
Description=Cuprum Authoritative Rust Core Daemon
After=network.target

[Service]
Type=simple
User=${TARGET_USER}
RuntimeDirectory=cuprum
RuntimeDirectoryMode=0750
Environment=PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/lib/wsl/lib
Environment=CUPRUM_HOME=${WORKSPACE_ROOT}
Environment=CUPRUM_WORKSPACE_ROOT=${WORKSPACE_ROOT}
Environment=CUPRUM_PROJECTS_ROOT=${WORKSPACE_ROOT}/projects
Environment=CUPRUM_RESULTS_ROOT=${WORKSPACE_ROOT}/results
Environment=CUPRUM_REGISTRY_PATH=${WORKSPACE_ROOT}/registry/data/electronics-tools.json
Environment=CUPRUM_SQLITE_PATH=${WORKSPACE_ROOT}/registry/cuprum.sqlite
Environment=CUPRUM_SOCKET_PATH=/run/cuprum/cuprum.sock
ExecStart=${BIN_DIR}/cuprumd
ExecStartPost=/bin/sh -c 'i=0; while [ ! -S /run/cuprum/cuprum.sock ] && [ \$i -lt 60 ]; do sleep 0.25; i=\$((i+1)); done; test -S /run/cuprum/cuprum.sock'
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

  cat > "${VER_SVC_TMP}" <<EOF
[Unit]
Description=Cuprum metadata-only upstream version discovery
After=network-online.target cuprumd.service
Wants=network-online.target

[Service]
Type=oneshot
User=${TARGET_USER}
Environment=CUPRUM_WORKSPACE_ROOT=${WORKSPACE_ROOT}
Environment=CUPRUM_SOCKET_PATH=/run/cuprum/cuprum.sock
ExecStart=${BIN_DIR}/cuprum update check --trigger systemd-timer --timeout 180
TimeoutStartSec=180
Nice=10

[Install]
WantedBy=multi-user.target
EOF

  cat > "${VER_TMR_TMP}" <<EOF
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

  if { [[ -d "${SYSTEMD_DIR}" ]] && [[ -w "${SYSTEMD_DIR}" ]]; } || { [[ ! -e "${SYSTEMD_DIR}" ]] && mkdir -p "${SYSTEMD_DIR}" 2>/dev/null; }; then
    install -m 0644 "${SVC_TMP}" "${SYSTEMD_DIR}/cuprumd.service"
    install -m 0644 "${VER_SVC_TMP}" "${SYSTEMD_DIR}/cuprum-version-check.service"
    install -m 0644 "${VER_TMR_TMP}" "${SYSTEMD_DIR}/cuprum-version-check.timer"
  else
    run_priv install -d -m 0755 "${SYSTEMD_DIR}"
    run_priv install -m 0644 "${SVC_TMP}" "${SYSTEMD_DIR}/cuprumd.service"
    run_priv install -m 0644 "${VER_SVC_TMP}" "${SYSTEMD_DIR}/cuprum-version-check.service"
    run_priv install -m 0644 "${VER_TMR_TMP}" "${SYSTEMD_DIR}/cuprum-version-check.timer"
  fi

  if [[ "$(ps -p 1 -o comm= 2>/dev/null || true)" == "systemd" ]]; then
    run_priv systemctl daemon-reload
    run_priv systemctl enable --now cuprumd.service
    run_priv systemctl restart cuprumd.service
    run_priv systemctl enable --now cuprum-version-check.timer
  else
    echo "INFO: Non-systemd init detected; systemd units staged only. Start daemon manually with '${BIN_DIR}/cuprumd' and schedule 'cuprum update check --trigger cron' every 14 days."
  fi
fi

# 10b. Configure shell profile integration (/etc/profile.d/cuprum.sh or CUPRUM_PROFILE_SCRIPT)
PROFILE_SCRIPT="${CUPRUM_PROFILE_SCRIPT:-/etc/profile.d/cuprum.sh}"
if [[ "${SKIP_SYSTEMD}" -eq 0 || -n "${CUPRUM_PROFILE_SCRIPT:-}" ]]; then
  PROF_TMP="${WORK_TMP}/cuprum.profile.sh"
  cat > "${PROF_TMP}" <<EOF
# Managed by Cuprum installer; removed automatically by uninstall.sh
export CUPRUM_WORKSPACE_ROOT="${WORKSPACE_ROOT}"
case ":\${PATH}:" in
  *:"${BIN_DIR}":*) ;;
  *) export PATH="${BIN_DIR}:\${PATH}" ;;
esac
EOF
  PROF_DIR="$(dirname "${PROFILE_SCRIPT}")"
  if { [[ -d "${PROF_DIR}" ]] && [[ -w "${PROF_DIR}" ]]; } || { [[ ! -e "${PROF_DIR}" ]] && mkdir -p "${PROF_DIR}" 2>/dev/null; }; then
    install -m 0644 "${PROF_TMP}" "${PROFILE_SCRIPT}"
  elif [[ "${SKIP_SYSTEMD}" -eq 0 ]]; then
    run_priv install -d -m 0755 "${PROF_DIR}"
    run_priv install -m 0644 "${PROF_TMP}" "${PROFILE_SCRIPT}"
  fi
fi

# Ensure workspace ownership matches TARGET_USER when elevated
if [[ "${EUID:-$(id -u)}" -eq 0 && "${TARGET_USER}" != "root" ]]; then
  chown -R "${TARGET_USER}:" "${WORKSPACE_ROOT}" 2>/dev/null || true
fi

# 11. Health check
echo "[9/9] Running Cuprum verification health checks..."
if [[ "${SKIP_DOCTOR}" -eq 0 ]]; then
  if [[ "${EUID:-$(id -u)}" -eq 0 && "${TARGET_USER}" != "root" ]]; then
    runuser -u "${TARGET_USER}" -- env CUPRUM_WORKSPACE_ROOT="${WORKSPACE_ROOT}" "${BIN_DIR}/cuprum" doctor >/dev/null
  else
    CUPRUM_WORKSPACE_ROOT="${WORKSPACE_ROOT}" "${BIN_DIR}/cuprum" doctor >/dev/null
  fi
fi

INSTALL_COMPLETED=1
rm -f "${CHECKPOINT_FILE}"

echo ""
echo "Cuprum v${RELEASE_VER} (${DISTRO_ID:-linux}/${ARCH}) installed cleanly into workspace '${WORKSPACE_ROOT}'."
echo "Configuration written to: ${INSTALL_YAML}"
echo "Try: cuprum status | cuprum doctor | cuprum library list"
