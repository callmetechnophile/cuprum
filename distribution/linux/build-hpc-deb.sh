#!/usr/bin/env bash
set -euo pipefail

# Build the cuprum-hpc Debian package containing:
# - /usr/bin/cuprum_controller
# - /usr/bin/cuprum_agent
# - /usr/bin/cuprum_mcp
# - /lib/systemd/system/cuprum-controller.service
# - /lib/systemd/system/cuprum-agent.service

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
VERSION="${CUPRUM_VERSION:-0.1.0}"
ARCH="${CUPRUM_DEB_ARCH:-amd64}"
OUT_DIR="${1:-${REPO_ROOT}/dist/hpc-deb}"
BIN_DIR="${CUPRUM_HPC_BIN_DIR:-${CARGO_TARGET_DIR:-${REPO_ROOT}/core/rust/target}/release}"

PKG_NAME="cuprum-hpc"
STAGE="$(mktemp -d)"
trap 'rm -rf "${STAGE}"' EXIT

PKG_ROOT="${STAGE}/${PKG_NAME}_${VERSION}_${ARCH}"
mkdir -p \
  "${PKG_ROOT}/DEBIAN" \
  "${PKG_ROOT}/usr/bin" \
  "${PKG_ROOT}/lib/systemd/system" \
  "${PKG_ROOT}/etc/cuprum"

for bin in cuprum_controller cuprum_agent cuprum_mcp; do
  if [[ ! -x "${BIN_DIR}/${bin}" ]]; then
    echo "error: expected executable binary at ${BIN_DIR}/${bin}" >&2
    exit 1
  fi
  install -m 0755 "${BIN_DIR}/${bin}" "${PKG_ROOT}/usr/bin/${bin}"
done

install -m 0644 "${REPO_ROOT}/packaging/hpc/cuprum-controller.service" \
  "${PKG_ROOT}/lib/systemd/system/cuprum-controller.service"
install -m 0644 "${REPO_ROOT}/packaging/hpc/cuprum-agent.service" \
  "${PKG_ROOT}/lib/systemd/system/cuprum-agent.service"

cat > "${PKG_ROOT}/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: admin
Priority: optional
Architecture: ${ARCH}
Depends: libc6, podman
Maintainer: Cuprum Maintainers <maintainers@cuprum.local>
Description: Cuprum single-cluster HPC control-plane daemons
 Includes cuprum_controller (mTLS + Prometheus /metrics), cuprum_agent
 (persistent heartbeat & bounded SQLite spool), cuprum_mcp, and hardened
 systemd service units.
EOF

mkdir -p "${OUT_DIR}"
DEB_PATH="${OUT_DIR}/${PKG_NAME}_${VERSION}_${ARCH}.deb"
dpkg-deb --build --root-owner-group "${PKG_ROOT}" "${DEB_PATH}"
sha256sum "${DEB_PATH}" > "${DEB_PATH}.sha256"
echo "built ${DEB_PATH}"
