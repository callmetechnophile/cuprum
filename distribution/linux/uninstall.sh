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
UNINSTALL_PROFILE="${CUPRUM_INSTALL_PROFILE:-all}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --workspace) WORKSPACE_ROOT="${2:?}"; shift 2 ;;
    --bin-dir) BIN_DIR="${2:?}"; shift 2 ;;
    --systemd-dir) SYSTEMD_DIR="${2:?}"; shift 2 ;;
    --purge-data) PURGE_DATA=1; shift ;;
    --skip-systemd) SKIP_SYSTEMD=1; shift ;;
    --profile) UNINSTALL_PROFILE="${2:?}"; shift 2 ;;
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

if [[ -x "${BIN_DIR}/cuprum" ]]; then
  CUPRUM_WORKSPACE_ROOT="${WORKSPACE_ROOT}" "${BIN_DIR}/cuprum" shutdown --no-backup >/dev/null 2>&1 || true
fi

if [[ "${SKIP_SYSTEMD}" -eq 0 && "$(ps -p 1 -o comm= 2>/dev/null || true)" == "systemd" ]]; then
  run_priv systemctl disable --now cuprum-version-check.timer cuprumd.service 2>/dev/null || true
fi

for unit in cuprumd.service cuprum-controller.service cuprum-agent.service cuprum-version-check.service cuprum-version-check.timer; do
  if [[ -f "${SYSTEMD_DIR}/${unit}" || -L "${SYSTEMD_DIR}/${unit}" ]]; then
    if [[ -w "${SYSTEMD_DIR}" ]]; then
      rm -f "${SYSTEMD_DIR}/${unit}" "${SYSTEMD_DIR}/multi-user.target.wants/${unit}" "${SYSTEMD_DIR}/timers.target.wants/${unit}"
    elif [[ "${SKIP_SYSTEMD}" -eq 0 ]]; then
      run_priv rm -f "${SYSTEMD_DIR}/${unit}" "${SYSTEMD_DIR}/multi-user.target.wants/${unit}" "${SYSTEMD_DIR}/timers.target.wants/${unit}"
    fi
  fi
done

if [[ "${SKIP_SYSTEMD}" -eq 0 && "$(ps -p 1 -o comm= 2>/dev/null || true)" == "systemd" ]]; then
  run_priv systemctl daemon-reload || true
fi

# Ensure no orphaned daemon processes targeting this binary/workspace remain running
if command -v pkill >/dev/null 2>&1; then
  pkill -TERM -f "${BIN_DIR}/cuprumd" >/dev/null 2>&1 || true
  sleep 0.2
fi

for bin in cuprum cuprumd cuprum_controller cuprum_agent cuprum_mcp; do
  if [[ -e "${BIN_DIR}/${bin}" || -L "${BIN_DIR}/${bin}" ]]; then
    if [[ -w "${BIN_DIR}" ]]; then
      rm -f "${BIN_DIR}/${bin}"
    else
      run_priv rm -f "${BIN_DIR}/${bin}"
    fi
  fi
done

# Remove Cuprum-owned symlinks inside BIN_DIR pointing into workspace or /opt/cuprum
if [[ -d "${BIN_DIR}" ]]; then
  for entry in "${BIN_DIR}"/*; do
    [[ -L "${entry}" ]] || continue
    target="$(readlink "${entry}" 2>/dev/null || true)"
    if [[ "${target}" == "${WORKSPACE_ROOT}/"* || "${target}" == "/opt/cuprum/"* ]]; then
      if [[ -w "${BIN_DIR}" ]]; then
        rm -f "${entry}"
      else
        run_priv rm -f "${entry}"
      fi
    fi
  done
fi

# Remove shell profile integration when installed
PROFILE_SCRIPT="${CUPRUM_PROFILE_SCRIPT:-/etc/profile.d/cuprum.sh}"
if [[ -e "${PROFILE_SCRIPT}" || -L "${PROFILE_SCRIPT}" ]]; then
  if [[ -w "$(dirname "${PROFILE_SCRIPT}")" ]]; then
    rm -f "${PROFILE_SCRIPT}"
  elif [[ "${SKIP_SYSTEMD}" -eq 0 ]]; then
    run_priv rm -f "${PROFILE_SCRIPT}"
  fi
fi

# Clean runtime socket, PID, lock, and daemon log artifacts
STATE_DIR="${CUPRUM_STATE_HOME:-${XDG_STATE_HOME:-${HOME}/.local/state}/cuprum}"
rm -f "${STATE_DIR}/cuprum.sock" "${STATE_DIR}/cuprum.sock.pid" "${STATE_DIR}/cuprumd.log" "${STATE_DIR}"/activation*.lock 2>/dev/null || true
if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}/cuprum" ]]; then
  rm -rf "${XDG_RUNTIME_DIR}/cuprum"
fi
RUNTIME_SOCK_DIR="${CUPRUM_RUNTIME_DIR:-/run/cuprum}"
if [[ -d "${RUNTIME_SOCK_DIR}" ]]; then
  if [[ -w "${RUNTIME_SOCK_DIR}" ]]; then
    rm -f "${RUNTIME_SOCK_DIR}/cuprum.sock" "${RUNTIME_SOCK_DIR}/cuprum.sock.pid" "${RUNTIME_SOCK_DIR}/activation.lock" 2>/dev/null || true
  elif [[ "${SKIP_SYSTEMD}" -eq 0 ]]; then
    run_priv rm -rf "${RUNTIME_SOCK_DIR}" 2>/dev/null || true
  fi
fi

rm -rf \
  "${WORKSPACE_ROOT}/bin" \
  "${WORKSPACE_ROOT}/cache" \
  "${WORKSPACE_ROOT}/config" \
  "${WORKSPACE_ROOT}/adapters" \
  "${WORKSPACE_ROOT}/interfaces" \
  "${WORKSPACE_ROOT}/environments" \
  "${WORKSPACE_ROOT}/dependencies" \
  "${WORKSPACE_ROOT}/reports"

# Preserve credential keyring (`secrets.env`) and user auth profiles during safe uninstall;
# remove only the workspace pointer unless --purge-data was explicitly confirmed.
USER_CFG_DIR="${HOME}/.config/cuprum"
if [[ -f "${USER_CFG_DIR}/workspace_root" ]]; then
  RECORDED_WS="$(cat "${USER_CFG_DIR}/workspace_root" 2>/dev/null || true)"
  if [[ "${RECORDED_WS}" == "${WORKSPACE_ROOT}" || "${PURGE_DATA}" -eq 1 ]]; then
    rm -f "${USER_CFG_DIR}/workspace_root"
  fi
fi

if [[ "${PURGE_DATA}" -eq 1 ]]; then
  rm -rf "${WORKSPACE_ROOT}/projects" "${WORKSPACE_ROOT}/registry" "${WORKSPACE_ROOT}/metadata" "${WORKSPACE_ROOT}/backups" "${WORKSPACE_ROOT}/results" "${USER_CFG_DIR}"
  echo "Cuprum uninstalled and user data purged under '${WORKSPACE_ROOT}'."
else
  echo "Cuprum binaries and cache uninstalled cleanly."
  echo "Preserved user data under '${WORKSPACE_ROOT}': projects/, registry/, metadata/, backups/, results/ (and '${USER_CFG_DIR}/secrets.env' if present)."
fi
