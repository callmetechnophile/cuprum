#!/usr/bin/env bash
set -euo pipefail

# Safely uninstalls Cuprum binaries, cache, and systemd services inside Debian while preserving
# user projects, registry data, metadata/session history, backups, and simulation results by default.

WORKSPACE_ROOT="${CUPRUM_WORKSPACE_ROOT:-}"
BIN_DIR="${CUPRUM_BIN_DIR:-/usr/local/bin}"
SYSTEMD_DIR="${CUPRUM_SYSTEMD_DIR:-/etc/systemd/system}"
PURGE_DATA=0
SKIP_SYSTEMD=0
ASSUME_YES=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --workspace) WORKSPACE_ROOT="${2:?}"; shift 2 ;;
    --bin-dir) BIN_DIR="${2:?}"; shift 2 ;;
    --systemd-dir) SYSTEMD_DIR="${2:?}"; shift 2 ;;
    --purge-data) PURGE_DATA=1; shift ;;
    --skip-systemd) SKIP_SYSTEMD=1; shift ;;
    --yes|-y) ASSUME_YES=1; shift ;;
    -h|--help)
      echo "Usage: uninstall.sh [--workspace <dir>] [--bin-dir <dir>] [--systemd-dir <dir>] [--purge-data] [--yes]"
      exit 0
      ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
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
    echo "ERROR: Elevated permissions needed for '$*'." >&2
    exit 1
  fi
}

if [[ -z "${WORKSPACE_ROOT}" && -f "${HOME}/.config/cuprum/workspace_root" ]]; then
  WORKSPACE_ROOT="$(cat "${HOME}/.config/cuprum/workspace_root")"
fi
WORKSPACE_ROOT="${WORKSPACE_ROOT:-${HOME}/Cuprum}"
if [[ -z "${WORKSPACE_ROOT}" || "${WORKSPACE_ROOT}" == "/" || "${WORKSPACE_ROOT}" == "/home" || "${WORKSPACE_ROOT}" == "/mnt" ]]; then
  echo "SECURITY ERROR: Refusing unsafe uninstall workspace path '${WORKSPACE_ROOT}'." >&2
  exit 4
fi

if [[ "${PURGE_DATA}" -eq 1 && "${ASSUME_YES}" -ne 1 ]]; then
  if [[ ! -t 0 ]]; then
    echo "Refusing to purge user data without --yes confirmation." >&2
    exit 3
  fi
  printf "WARNING: --purge-data will delete projects, registry, metadata, and backups under '%s'. Confirm? [y/N]: " "${WORKSPACE_ROOT}"
  read -r reply
  if [[ ! "${reply}" =~ ^[Yy]$ ]]; then
    echo "Purge aborted; preserving user data and removing binaries only."
    PURGE_DATA=0
  fi
fi

if [[ "${SKIP_SYSTEMD}" -eq 0 && "$(ps -p 1 -o comm= 2>/dev/null || true)" == "systemd" ]]; then
  run_priv systemctl disable --now cuprum-version-check.timer cuprumd.service 2>/dev/null || true
fi

for unit in cuprumd.service cuprum-version-check.service cuprum-version-check.timer; do
  if [[ -f "${SYSTEMD_DIR}/${unit}" ]]; then
    if [[ -w "${SYSTEMD_DIR}" ]]; then
      rm -f "${SYSTEMD_DIR}/${unit}"
    else
      run_priv rm -f "${SYSTEMD_DIR}/${unit}"
    fi
  fi
done

if [[ "${SKIP_SYSTEMD}" -eq 0 && "$(ps -p 1 -o comm= 2>/dev/null || true)" == "systemd" ]]; then
  run_priv systemctl daemon-reload || true
fi

for bin in cuprum cuprumd; do
  if [[ -e "${BIN_DIR}/${bin}" ]]; then
    if [[ -w "${BIN_DIR}" ]]; then
      rm -f "${BIN_DIR}/${bin}"
    else
      run_priv rm -f "${BIN_DIR}/${bin}"
    fi
  fi
done

rm -rf "${WORKSPACE_ROOT}/bin" "${WORKSPACE_ROOT}/cache" "${WORKSPACE_ROOT}/config" "${HOME}/.config/cuprum"

if [[ "${PURGE_DATA}" -eq 1 ]]; then
  rm -rf "${WORKSPACE_ROOT}/projects" "${WORKSPACE_ROOT}/registry" "${WORKSPACE_ROOT}/metadata" "${WORKSPACE_ROOT}/backups" "${WORKSPACE_ROOT}/results"
  echo "Cuprum uninstalled and user data purged under '${WORKSPACE_ROOT}'."
else
  echo "Cuprum binaries and cache uninstalled cleanly."
  echo "Preserved user data under '${WORKSPACE_ROOT}': projects/, registry/, metadata/, backups/, results/."
fi
