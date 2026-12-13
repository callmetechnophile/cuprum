#!/usr/bin/env bash
set -euo pipefail

# Cuprum Debian application updater (independent of 14-day engineering tool discovery).
# Checks GitHub Releases, requires explicit user confirmation, verifies signatures, and preserves user data.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE_ROOT="${CUPRUM_WORKSPACE_ROOT:-}"
CERT_PATH="${CUPRUM_RELEASE_CERT:-}"
RELEASE_DIR=""
ASSUME_YES=0
BIN_DIR="${CUPRUM_BIN_DIR:-}"
SYSTEMD_DIR="${CUPRUM_SYSTEMD_DIR:-}"
SKIP_PACKAGES="${CUPRUM_SKIP_PACKAGES:-0}"
SKIP_SYSTEMD="${CUPRUM_SKIP_SYSTEMD:-0}"
SKIP_DOCTOR="${CUPRUM_SKIP_DOCTOR:-0}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --workspace) WORKSPACE_ROOT="${2:?}"; shift 2 ;;
    --cert) CERT_PATH="${2:?}"; shift 2 ;;
    --release-dir) RELEASE_DIR="${2:?}"; shift 2 ;;
    --bin-dir) BIN_DIR="${2:?}"; shift 2 ;;
    --systemd-dir) SYSTEMD_DIR="${2:?}"; shift 2 ;;
    --skip-packages) SKIP_PACKAGES=1; shift ;;
    --skip-systemd) SKIP_SYSTEMD=1; shift ;;
    --skip-doctor) SKIP_DOCTOR=1; shift ;;
    --yes|-y|--confirm) ASSUME_YES=1; shift ;;
    -h|--help)
      echo "Usage: update.sh [--workspace <dir>] [--cert <pem>] [--release-dir <dir>] [--yes]"
      exit 0
      ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

if [[ -z "${WORKSPACE_ROOT}" && -f "${HOME}/.config/cuprum/workspace_root" ]]; then
  WORKSPACE_ROOT="$(cat "${HOME}/.config/cuprum/workspace_root")"
fi
WORKSPACE_ROOT="${WORKSPACE_ROOT:-${HOME}/Cuprum}"
INSTALL_YAML="${WORKSPACE_ROOT}/config/installation.yaml"

installed_ver="0.1.0"
if [[ -f "${INSTALL_YAML}" ]]; then
  parsed_ver="$(sed -n 's/^[[:space:]]*version:[[:space:]]*"\{0,1\}\([^"]*\)"\{0,1\}/\1/p' "${INSTALL_YAML}" | head -n 1)"
  if [[ -n "${parsed_ver}" ]]; then
    installed_ver="${parsed_ver}"
  fi
fi

echo "Checking Cuprum application updates (installed: v${installed_ver})..."
if [[ -n "${RELEASE_DIR}" && -f "${RELEASE_DIR}/manifest.json" ]]; then
  latest_ver="$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "${RELEASE_DIR}/manifest.json" | head -n 1)"
  update_avail="true"
  if [[ "${latest_ver}" == "${installed_ver}" ]]; then
    update_avail="false"
  fi
  echo "Local release bundle version: v${latest_ver} (update_available=${update_avail})"
else
  VER_CHECK="${SCRIPT_DIR}/../common/version-check.sh"
  if [[ -x "${VER_CHECK}" ]]; then
    info="$("${VER_CHECK}" "${installed_ver}")"
  else
    info="$(bash "${VER_CHECK}" "${installed_ver}")"
  fi
  echo "${info}"
  if printf '%s' "${info}" | grep -q '"update_available":false'; then
    echo "Cuprum application is already up to date (or no newer release is published)."
    exit 0
  fi
  latest_ver="$(printf '%s' "${info}" | sed -n 's/.*"latest_version":"\([^"]*\)".*/\1/p')"
fi

if [[ "${ASSUME_YES}" -ne 1 ]]; then
  if [[ ! -t 0 ]]; then
    echo "Authorization required: pass --yes to apply Cuprum application update to v${latest_ver:-latest}." >&2
    exit 3
  fi
  printf "Authorize upgrading Cuprum application to v%s (user projects/data preserved)? [y/N]: " "${latest_ver:-latest}"
  read -r reply
  if [[ ! "${reply}" =~ ^[Yy]$ ]]; then
    echo "Update cancelled by user."
    exit 0
  fi
fi

INSTALL_ARGS=(--workspace "${WORKSPACE_ROOT}" --non-interactive --repair)
if [[ -n "${CERT_PATH}" ]]; then
  INSTALL_ARGS+=(--cert "${CERT_PATH}")
fi
if [[ -n "${RELEASE_DIR}" ]]; then
  INSTALL_ARGS+=(--release-dir "${RELEASE_DIR}")
fi
if [[ -n "${BIN_DIR}" ]]; then
  INSTALL_ARGS+=(--bin-dir "${BIN_DIR}")
fi
if [[ -n "${SYSTEMD_DIR}" ]]; then
  INSTALL_ARGS+=(--systemd-dir "${SYSTEMD_DIR}")
fi
if [[ "${SKIP_PACKAGES}" == "1" ]]; then
  INSTALL_ARGS+=(--skip-packages)
fi
if [[ "${SKIP_SYSTEMD}" == "1" ]]; then
  INSTALL_ARGS+=(--skip-systemd)
fi
if [[ "${SKIP_DOCTOR}" == "1" ]]; then
  INSTALL_ARGS+=(--skip-doctor)
fi

bash "${SCRIPT_DIR}/install.sh" "${INSTALL_ARGS[@]}"
