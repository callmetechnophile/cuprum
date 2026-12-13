#!/usr/bin/env bash
set -euo pipefail

# Builds reproducible Cuprum Linux release archives, checksums.txt, manifest.json, and cryptographic signatures.

VERSION=""
CHANNEL="stable"
OUT_DIR=""
AMD64_BIN_DIR=""
ARM64_BIN_DIR=""
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SIGNING_KEY="${CUPRUM_SIGNING_KEY_PATH:-}"
RELEASE_DATE="${CUPRUM_RELEASE_DATE:-$(date -u +"%Y-%m-%dT%H:%M:%SZ")}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="${2:?}"; shift 2 ;;
    --channel) CHANNEL="${2:?}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?}"; shift 2 ;;
    --amd64-bin-dir) AMD64_BIN_DIR="${2:?}"; shift 2 ;;
    --arm64-bin-dir) ARM64_BIN_DIR="${2:?}"; shift 2 ;;
    --signing-key) SIGNING_KEY="${2:?}"; shift 2 ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

VERSION="${VERSION#v}"
if [[ -z "${VERSION}" ]]; then
  echo "Usage: package-release.sh --version <x.y.z> [--channel stable] --out-dir <dir> [--amd64-bin-dir <dir>] [--arm64-bin-dir <dir>] [--signing-key <priv.pem>]" >&2
  exit 2
fi

OUT_DIR="${OUT_DIR:-${REPO_ROOT}/distribution/release}"
mkdir -p "${OUT_DIR}"

build_arch_archive() {
  local arch="$1"
  local bin_dir="$2"
  local stage
  stage="$(mktemp -d)"
  trap 'rm -rf "${stage}"' RETURN

  mkdir -p "${stage}/cuprum/bin" "${stage}/cuprum/registry" "${stage}/cuprum/systemd"
  cp "${bin_dir}/cuprum" "${stage}/cuprum/bin/cuprum"
  cp "${bin_dir}/cuprumd" "${stage}/cuprum/bin/cuprumd"
  chmod 0755 "${stage}/cuprum/bin/cuprum" "${stage}/cuprum/bin/cuprumd"

  cp -r "${REPO_ROOT}/registry/schema" "${stage}/cuprum/registry/"
  cp -r "${REPO_ROOT}/registry/data" "${stage}/cuprum/registry/"
  if [[ -d "${REPO_ROOT}/registry/catalog" ]]; then
    cp -r "${REPO_ROOT}/registry/catalog" "${stage}/cuprum/registry/"
  fi
  if [[ -d "${REPO_ROOT}/installer/systemd" ]]; then
    cp -r "${REPO_ROOT}/installer/systemd/"* "${stage}/cuprum/systemd/"
  fi

  local out_tar="${OUT_DIR}/cuprum-linux-${arch}.tar.gz"
  tar --sort=name --mtime="@0" --owner=0 --group=0 --numeric-owner -czf "${out_tar}" -C "${stage}" cuprum
  echo "${out_tar}"
}

ARTIFACTS_JSON=""
: > "${OUT_DIR}/checksums.txt"

add_artifact_json() {
  local arch="$1"
  local filepath="$2"
  local fname size sha
  fname="$(basename "${filepath}")"
  size="$(wc -c < "${filepath}" | tr -d '[:space:]')"
  sha="$(sha256sum "${filepath}" | awk '{print $1}')"
  echo "${sha}  ${fname}" >> "${OUT_DIR}/checksums.txt"
  local entry
  entry="    \"${arch}\": {\"filename\": \"${fname}\", \"architecture\": \"${arch}\", \"size_bytes\": ${size}, \"sha256\": \"${sha}\"}"
  if [[ -z "${ARTIFACTS_JSON}" ]]; then
    ARTIFACTS_JSON="${entry}"
  else
    ARTIFACTS_JSON="${ARTIFACTS_JSON},"$'\n'"${entry}"
  fi
}

if [[ -n "${AMD64_BIN_DIR}" ]]; then
  tar_amd64="$(build_arch_archive amd64 "${AMD64_BIN_DIR}")"
  add_artifact_json amd64 "${tar_amd64}"
fi

if [[ -n "${ARM64_BIN_DIR}" ]]; then
  tar_arm64="$(build_arch_archive arm64 "${ARM64_BIN_DIR}")"
  add_artifact_json arm64 "${tar_arm64}"
fi

if [[ -z "${ARTIFACTS_JSON}" ]]; then
  echo "ERROR: Supply at least one --amd64-bin-dir or --arm64-bin-dir containing cuprum and cuprumd binaries." >&2
  exit 2
fi

cp "${REPO_ROOT}/distribution/windows/install.ps1" "${OUT_DIR}/install.ps1"
cp "${REPO_ROOT}/distribution/linux/install.sh" "${OUT_DIR}/install.sh"

cat > "${OUT_DIR}/manifest.json" <<EOF
{
  "schema_version": "1.0",
  "version": "${VERSION}",
  "channel": "${CHANNEL}",
  "release_date": "${RELEASE_DATE}",
  "repository": "https://github.com/callmetechnophile/cuprum",
  "supported_debian_versions": ["debian-12-bookworm", "debian-13-trixie"],
  "minimum_installer_version": "0.1.0",
  "signature_algorithm": "rsa-sha256-x509",
  "signature_file": "manifest.json.sig",
  "artifacts": {
${ARTIFACTS_JSON}
  }
}
EOF

if [[ -n "${SIGNING_KEY}" ]]; then
  openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/manifest.json.sig" "${OUT_DIR}/manifest.json"
  openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/install.sh.sig" "${OUT_DIR}/install.sh"
  openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/install.ps1.sig" "${OUT_DIR}/install.ps1"
  echo "Signed release manifest and installers written to ${OUT_DIR}"
else
  echo "Release artifacts and manifest written to ${OUT_DIR} (unsigned; pass --signing-key in CI to sign)."
fi
