#!/usr/bin/env bash
set -euo pipefail

# Builds reproducible Cuprum Linux release archives, checksums.txt, manifest.json, and cryptographic signatures.

if ! command -v python3 >/dev/null 2>&1; then
  echo "ERROR: python3 is required by package-release.sh for CycloneDX SBOM generation and certificate hashing." >&2
  exit 1
fi

VERSION=""
CHANNEL="stable"
OUT_DIR=""
AMD64_BIN_DIR=""
ARM64_BIN_DIR=""
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SIGNING_KEY="${CUPRUM_SIGNING_KEY_PATH:-}"
PUBLIC_CERT_PATH="${CUPRUM_RELEASE_CERT:-}"
RELEASE_DATE="${CUPRUM_RELEASE_DATE:-$(date -u +"%Y-%m-%dT%H:%M:%SZ")}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="${2:?}"; shift 2 ;;
    --channel) CHANNEL="${2:?}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?}"; shift 2 ;;
    --amd64-bin-dir) AMD64_BIN_DIR="${2:?}"; shift 2 ;;
    --arm64-bin-dir) ARM64_BIN_DIR="${2:?}"; shift 2 ;;
    --signing-key) SIGNING_KEY="${2:?}"; shift 2 ;;
    --cert) PUBLIC_CERT_PATH="${2:?}"; shift 2 ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

VERSION="${VERSION#v}"
if [[ -z "${VERSION}" ]]; then
  echo "Usage: package-release.sh --version <x.y.z> [--channel stable] --out-dir <dir> [--amd64-bin-dir <dir>] [--arm64-bin-dir <dir>] --signing-key <priv.pem> --cert <pub-cert.pem>" >&2
  exit 2
fi

if [[ -z "${SIGNING_KEY}" || ! -s "${SIGNING_KEY}" ]]; then
  echo "SECURITY ERROR: Signing private key (--signing-key or CUPRUM_SIGNING_KEY_PATH) is required for release packaging." >&2
  exit 20
fi
if [[ -z "${PUBLIC_CERT_PATH}" || ! -s "${PUBLIC_CERT_PATH}" ]]; then
  echo "SECURITY ERROR: Release X.509 certificate (--cert or CUPRUM_RELEASE_CERT) is required so installers embed pinned trust material." >&2
  exit 20
fi
if ! openssl x509 -in "${PUBLIC_CERT_PATH}" -noout >/dev/null 2>&1; then
  echo "SECURITY ERROR: Release certificate '${PUBLIC_CERT_PATH}' is not a valid X.509 PEM certificate." >&2
  exit 20
fi

OUT_DIR="${OUT_DIR:-${REPO_ROOT}/distribution/release}"
mkdir -p "${OUT_DIR}"

build_arch_archive() {
  local arch="$1"
  local bin_dir="$2"
  local stage
  stage="$(mktemp -d)"
  trap 'rm -rf "${stage}"' RETURN

  mkdir -p "${stage}/cuprum/bin" "${stage}/cuprum/registry" "${stage}/cuprum/systemd" \
    "${stage}/cuprum/adapters" "${stage}/cuprum/interfaces/python" "${stage}/cuprum/environments" \
    "${stage}/cuprum/dependencies" "${stage}/cuprum/reports/dependency-audit"
  cp "${bin_dir}/cuprum" "${stage}/cuprum/bin/cuprum"
  cp "${bin_dir}/cuprumd" "${stage}/cuprum/bin/cuprumd"
  chmod 0755 "${stage}/cuprum/bin/cuprum" "${stage}/cuprum/bin/cuprumd"

  cp -r "${REPO_ROOT}/registry/schema" "${stage}/cuprum/registry/"
  cp -r "${REPO_ROOT}/registry/data" "${stage}/cuprum/registry/"
  if [[ -d "${REPO_ROOT}/registry/catalog" ]]; then
    cp -r "${REPO_ROOT}/registry/catalog" "${stage}/cuprum/registry/"
  fi
  if [[ -d "${REPO_ROOT}/dependencies" ]]; then
    cp -r "${REPO_ROOT}/dependencies/"* "${stage}/cuprum/dependencies/"
  fi
  if [[ -f "${REPO_ROOT}/reports/dependency-audit/tool-dependency-matrix.json" ]]; then
    cp "${REPO_ROOT}/reports/dependency-audit/tool-dependency-matrix.json" "${stage}/cuprum/reports/dependency-audit/"
  fi
  if [[ -d "${REPO_ROOT}/adapters" ]]; then
    rsync -a --exclude='__pycache__' --exclude='*.pyc' "${REPO_ROOT}/adapters/" "${stage}/cuprum/adapters/" 2>/dev/null || \
      (cd "${REPO_ROOT}/adapters" && tar --exclude='__pycache__' --exclude='*.pyc' -cf - . | tar -xf - -C "${stage}/cuprum/adapters")
  fi
  if [[ -d "${REPO_ROOT}/interfaces/python/cuprum_api" ]]; then
    mkdir -p "${stage}/cuprum/interfaces/python/cuprum_api"
    (cd "${REPO_ROOT}/interfaces/python/cuprum_api" && tar --exclude='__pycache__' --exclude='*.pyc' -cf - . | tar -xf - -C "${stage}/cuprum/interfaces/python/cuprum_api")
    if [[ -f "${REPO_ROOT}/interfaces/python/pyproject.toml" ]]; then
      cp "${REPO_ROOT}/interfaces/python/pyproject.toml" "${stage}/cuprum/interfaces/python/pyproject.toml"
    fi
    if [[ -f "${REPO_ROOT}/interfaces/python/README.md" ]]; then
      cp "${REPO_ROOT}/interfaces/python/README.md" "${stage}/cuprum/interfaces/python/README.md"
    fi
  fi
  if [[ -d "${REPO_ROOT}/environments" ]]; then
    cp -r "${REPO_ROOT}/environments/"* "${stage}/cuprum/environments/"
  fi
  # Emit parameterized systemd unit templates rather than developer-specific host units
  cat > "${stage}/cuprum/systemd/cuprumd.service.template" <<'DAEMON_UNIT'
[Unit]
Description=Cuprum Authoritative Rust Core Daemon
After=network.target

[Service]
Type=simple
User=__TARGET_USER__
RuntimeDirectory=cuprum
RuntimeDirectoryMode=0750
Environment=CUPRUM_HOME=__WORKSPACE_ROOT__
Environment=CUPRUM_WORKSPACE_ROOT=__WORKSPACE_ROOT__
Environment=CUPRUM_PROJECTS_ROOT=__WORKSPACE_ROOT__/projects
Environment=CUPRUM_RESULTS_ROOT=__WORKSPACE_ROOT__/results
Environment=CUPRUM_REGISTRY_PATH=__WORKSPACE_ROOT__/registry/data/electronics-tools.json
Environment=CUPRUM_SQLITE_PATH=__WORKSPACE_ROOT__/registry/cuprum.sqlite
Environment=CUPRUM_SOCKET_PATH=/run/cuprum/cuprum.sock
ExecStart=__BIN_DIR__/cuprumd
ExecStartPost=/bin/sh -c 'i=0; while [ ! -S /run/cuprum/cuprum.sock ] && [ $i -lt 60 ]; do sleep 0.25; i=$((i+1)); done; test -S /run/cuprum/cuprum.sock'
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
DAEMON_UNIT
  cat > "${stage}/cuprum/systemd/cuprum-version-check.service.template" <<'UNIT'
[Unit]
Description=Cuprum metadata-only upstream version discovery
After=network-online.target cuprumd.service
Wants=network-online.target

[Service]
Type=oneshot
User=__TARGET_USER__
Environment=CUPRUM_WORKSPACE_ROOT=__WORKSPACE_ROOT__
Environment=CUPRUM_SOCKET_PATH=/run/cuprum/cuprum.sock
ExecStart=__BIN_DIR__/cuprum update check --trigger systemd-timer --timeout 180
TimeoutStartSec=240
Nice=10

[Install]
WantedBy=multi-user.target
UNIT
  if [[ -f "${REPO_ROOT}/installer/systemd/cuprum-version-check.timer" ]]; then
    cp "${REPO_ROOT}/installer/systemd/cuprum-version-check.timer" "${stage}/cuprum/systemd/"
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

# Generate CycloneDX 1.5 SBOM covering Rust Cargo.lock, Python lockfile, and release artifacts
SBOM_FILE="${OUT_DIR}/sbom.cdx.json"
python3 - "${REPO_ROOT}" "${SBOM_FILE}" "${VERSION}" "${RELEASE_DATE}" <<'PYEOF'
import hashlib, json, pathlib, re, sys, uuid

repo = pathlib.Path(sys.argv[1])
sbom_out = pathlib.Path(sys.argv[2])
version = sys.argv[3]
release_date = sys.argv[4]

components = []
cargo_lock = repo / "core" / "rust" / "Cargo.lock"
if cargo_lock.exists():
    txt = cargo_lock.read_text(encoding="utf-8", errors="replace")
    for block in txt.split("[[package]]")[1:]:
        name_m = re.search(r'^name\s*=\s*"([^"]+)"', block, re.M)
        ver_m = re.search(r'^version\s*=\s*"([^"]+)"', block, re.M)
        chk_m = re.search(r'^checksum\s*=\s*"([^"]+)"', block, re.M)
        if name_m and ver_m:
            comp = {
                "type": "library",
                "name": name_m.group(1),
                "version": ver_m.group(1),
                "purl": f"pkg:cargo/{name_m.group(1)}@{ver_m.group(1)}",
            }
            if chk_m:
                comp["hashes"] = [{"alg": "SHA-256", "content": chk_m.group(1)}]
            components.append(comp)

py_lock = repo / "dependencies" / "python-requirements.lock"
if py_lock.exists():
    for raw in py_lock.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        spec = line.split("#", 1)[0].strip()
        if "==" in spec:
            pkg, pver = spec.split("==", 1)
            components.append({
                "type": "library",
                "name": pkg,
                "version": pver,
                "purl": f"pkg:pypi/{pkg.lower()}@{pver}",
            })

bom = {
    "bomFormat": "CycloneDX",
    "specVersion": "1.5",
    "serialNumber": f"urn:uuid:{uuid.uuid5(uuid.NAMESPACE_URL, f'https://github.com/callmetechnophile/cuprum/releases/v{version}')}",
    "version": 1,
    "metadata": {
        "timestamp": release_date,
        "component": {
            "type": "application",
            "name": "cuprum",
            "version": version,
        },
    },
    "components": components,
}
sbom_out.write_text(json.dumps(bom, indent=2) + "\n", encoding="utf-8")
PYEOF
SBOM_SHA="$(sha256sum "${SBOM_FILE}" | awk '{print $1}')"
echo "${SBOM_SHA}  sbom.cdx.json" >> "${OUT_DIR}/checksums.txt"

python3 - "${PUBLIC_CERT_PATH}" "${OUT_DIR}/install.ps1" "${OUT_DIR}/install.sh" <<'PYEOF'
import pathlib, sys

cert_pem = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").strip()
if "BEGIN CERTIFICATE" not in cert_pem or "END CERTIFICATE" not in cert_pem:
    raise SystemExit("Pinned release certificate must contain valid PEM markers.")

ps1 = pathlib.Path(sys.argv[2])
sh = pathlib.Path(sys.argv[3])
ps1_txt = ps1.read_text(encoding="utf-8")
ps1_anchor = '$PinnedCertPem = if ($env:CUPRUM_PINNED_RELEASE_CERT_PEM) { $env:CUPRUM_PINNED_RELEASE_CERT_PEM } else { "" }'
if ps1_anchor not in ps1_txt:
    raise SystemExit("install.ps1 missing PinnedCertPem placeholder")
ps1_txt = ps1_txt.replace(
    ps1_anchor,
    '$PinnedCertPem = if ($env:CUPRUM_PINNED_RELEASE_CERT_PEM) { $env:CUPRUM_PINNED_RELEASE_CERT_PEM } else { @\'\n' + cert_pem + '\n\'@ }'
)
ps1.write_text(ps1_txt, encoding="utf-8")

sh_txt = sh.read_text(encoding="utf-8")
sh_anchor = 'PINNED_RELEASE_CERT_PEM="${CUPRUM_PINNED_RELEASE_CERT_PEM:-}"'
if sh_anchor not in sh_txt:
    raise SystemExit("install.sh missing PINNED_RELEASE_CERT_PEM placeholder")
sh_replacement = (
    'PINNED_RELEASE_CERT_PEM="${CUPRUM_PINNED_RELEASE_CERT_PEM:-$(cat <<\'__CUPRUM_PINNED_CERT__\'\n'
    + cert_pem
    + '\n__CUPRUM_PINNED_CERT__\n)}"'
)
sh_txt = sh_txt.replace(sh_anchor, sh_replacement)
sh.write_text(sh_txt, encoding="utf-8")
PYEOF

grep -q 'BEGIN CERTIFICATE' "${OUT_DIR}/install.ps1"
grep -q 'BEGIN CERTIFICATE' "${OUT_DIR}/install.sh"
bash -n "${OUT_DIR}/install.sh"

cat > "${OUT_DIR}/manifest.json" <<EOF
{
  "schema_version": "1.0",
  "version": "${VERSION}",
  "channel": "${CHANNEL}",
  "release_date": "${RELEASE_DATE}",
  "repository": "https://github.com/callmetechnophile/cuprum",
  "supported_debian_versions": ["debian-12-bookworm", "debian-13-trixie"],
  "supported_linux_families": ["debian", "ubuntu", "fedora", "rhel", "arch", "suse", "alpine", "gentoo"],
  "minimum_installer_version": "0.1.0",
  "signature_algorithm": "rsa-sha256-x509",
  "signature_file": "manifest.json.sig",
  "sbom": {
    "filename": "sbom.cdx.json",
    "format": "CycloneDX-1.5",
    "sha256": "${SBOM_SHA}"
  },
  "artifacts": {
${ARTIFACTS_JSON}
  }
}
EOF

openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/manifest.json.sig" "${OUT_DIR}/manifest.json"
openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/install.sh.sig" "${OUT_DIR}/install.sh"
openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/install.ps1.sig" "${OUT_DIR}/install.ps1"
openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/sbom.cdx.json.sig" "${OUT_DIR}/sbom.cdx.json"

PUB_VERIFY_TMP="$(mktemp)"
trap 'rm -f "${PUB_VERIFY_TMP}"' EXIT
openssl x509 -in "${PUBLIC_CERT_PATH}" -pubkey -noout > "${PUB_VERIFY_TMP}"
for f in manifest.json install.sh install.ps1 sbom.cdx.json; do
  openssl dgst -sha256 -verify "${PUB_VERIFY_TMP}" -signature "${OUT_DIR}/${f}.sig" "${OUT_DIR}/${f}" >/dev/null
done
cp "${PUBLIC_CERT_PATH}" "${OUT_DIR}/release-cert.pem"
echo "Signed and verified release manifest, SBOM, installers, and pinned trust cert in ${OUT_DIR}"
