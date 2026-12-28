#!/usr/bin/env bash
set -euo pipefail

# Build reproducible Linux amd64 release bundles for both Cuprum editions:
#   - cuprum_non_hpc_v1.0.0 (126 tools: cuprum + cuprum_mcp)
#   - cuprum_hpc_v1.0.0     (137 tools: cuprum + cuprum_controller + cuprum_agent + cuprum_mcp + HPC configs)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/mnt/d/Packages/target-linux}"
OUT_DIR="${1:-/mnt/d/Packages/releases}"
NON_HPC_VER="cuprum_non_hpc_v1.0.0"
HPC_VER="cuprum_hpc_v1.0.0"
ARCH="linux_amd64"
COMMIT="$(git -C "${REPO_ROOT}" rev-parse HEAD)"
RUSTC_VER="$(rustc --version)"
BUILT_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

mkdir -p "${OUT_DIR}"

echo "=== Building release binaries (cuprum, cuprum_controller, cuprum_agent, cuprum_mcp) ==="
cargo build --release --locked --manifest-path "${REPO_ROOT}/core/rust/Cargo.toml" \
  -p cuprum-cli --bin cuprum \
  -p hpc-control-plane --bin cuprum_controller --bin cuprum_agent --bin cuprum_mcp

BIN_DIR="${CARGO_TARGET_DIR}/release"
STAGE="$(mktemp -d)"
trap 'rm -rf "${STAGE}"' EXIT

package_edition() {
  local edition="$1"
  local tool_count="$2"
  local reg_file="$3"
  shift 3
  local bins=("$@")

  local root="${STAGE}/${edition}_${ARCH}"
  mkdir -p "${root}/bin" "${root}/registry"
  for b in "${bins[@]}"; do
    install -m 0755 "${BIN_DIR}/${b}" "${root}/bin/${b}"
  done
  install -m 0644 "${REPO_ROOT}/${reg_file}" "${root}/registry/electronics-tools.json"
  install -m 0644 "${REPO_ROOT}/README.md" "${root}/README.md"
  install -m 0644 "${REPO_ROOT}/commands.md" "${root}/commands.md"
  install -m 0644 "${REPO_ROOT}/LICENSE" "${root}/LICENSE"

  if [[ "${edition}" == "${HPC_VER}" ]]; then
    mkdir -p "${root}/packaging" "${root}/deployment"
    cp -r "${REPO_ROOT}/packaging/hpc" "${root}/packaging/hpc"
    cp -r "${REPO_ROOT}/deployment/monitoring" "${root}/deployment/monitoring"
    cp -r "${REPO_ROOT}/deployment/ansible" "${root}/deployment/ansible"
  fi

  local tar_name="${edition}_${ARCH}.tar.gz"
  local tar_path="${OUT_DIR}/${tar_name}"
  tar --sort=name --mtime='UTC 2026-01-01' --owner=0 --group=0 --numeric-owner \
    -C "${STAGE}" -czf "${tar_path}" "${edition}_${ARCH}"

  (cd "${OUT_DIR}" && sha256sum "${tar_name}" > "${tar_name}.sha256")
  local digest
  digest="$(cut -d' ' -f1 "${tar_path}.sha256")"

  cat > "${tar_path}.metadata.json" <<EOF
{
  "edition": "${edition}",
  "architecture": "${ARCH}",
  "target_triple": "x86_64-unknown-linux-gnu",
  "tool_count": ${tool_count},
  "binaries": $(printf '%s\n' "${bins[@]}" | /opt/cuprum/venv/bin/python3 -c 'import sys,json; print(json.dumps([l.strip() for l in sys.stdin]))'),
  "registry_file": "${reg_file}",
  "commit": "${COMMIT}",
  "rustc": "${RUSTC_VER}",
  "sha256": "${digest}",
  "built_at": "${BUILT_AT}"
}
EOF
  echo "Built ${tar_path} (sha256:${digest})"
}

package_edition "${NON_HPC_VER}" 126 "registry/editions/electronics-tools.non-hpc.json" \
  cuprum cuprum_mcp

package_edition "${HPC_VER}" 137 "registry/editions/electronics-tools.hpc.json" \
  cuprum cuprum_controller cuprum_agent cuprum_mcp

ls -lh "${OUT_DIR}"
