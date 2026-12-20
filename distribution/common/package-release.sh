#!/usr/bin/env bash
set -euo pipefail

# Builds reproducible Cuprum Linux release archives, checksums.txt,
# CycloneDX 1.5 + SPDX 2.3 SBOMs, manifest.json, and cryptographic signatures.

if ! command -v python3 >/dev/null 2>&1; then
  echo "ERROR: python3 is required by package-release.sh for SBOM generation and manifest checks." >&2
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
COMMIT_SHA="${CUPRUM_BUILD_COMMIT:-}"
RUST_TOOLCHAIN_VER=""
SOURCE_EPOCH="${SOURCE_DATE_EPOCH:-}"
RELEASE_DATE="${CUPRUM_RELEASE_DATE:-}"
BUILD_NATIVE=0
VERIFY_REPRODUCIBLE=0
REPRO_CHECKED=0
COSIGN_OIDC=0
WORK_CLEANUP_DIRS=()

cleanup_dirs() {
  for d in "${WORK_CLEANUP_DIRS[@]}"; do
    if [[ -n "${d}" && -e "${d}" ]]; then
      rm -rf "${d}"
    fi
  done
}
trap cleanup_dirs EXIT

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="${2:?}"; shift 2 ;;
    --channel) CHANNEL="${2:?}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?}"; shift 2 ;;
    --amd64-bin-dir) AMD64_BIN_DIR="${2:?}"; shift 2 ;;
    --arm64-bin-dir) ARM64_BIN_DIR="${2:?}"; shift 2 ;;
    --signing-key) SIGNING_KEY="${2:?}"; shift 2 ;;
    --cert) PUBLIC_CERT_PATH="${2:?}"; shift 2 ;;
    --commit) COMMIT_SHA="${2:?}"; shift 2 ;;
    --rust-toolchain) RUST_TOOLCHAIN_VER="${2:?}"; shift 2 ;;
    --source-date-epoch) SOURCE_EPOCH="${2:?}"; shift 2 ;;
    --build-native) BUILD_NATIVE=1; shift ;;
    --verify-reproducible) VERIFY_REPRODUCIBLE=1; shift ;;
    --reproducibility-verified) REPRO_CHECKED=1; shift ;;
    --cosign-oidc) COSIGN_OIDC=1; shift ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

VERSION="${VERSION#v}"
if [[ -z "${VERSION}" ]]; then
  echo "Usage: package-release.sh --version <x.y.z> [--channel stable] --out-dir <dir> [--amd64-bin-dir <dir>] [--arm64-bin-dir <dir>] [--build-native] [--verify-reproducible] --signing-key <priv.pem> --cert <pub-cert.pem>" >&2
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

if [[ -z "${COMMIT_SHA}" ]]; then
  if command -v git >/dev/null 2>&1 && git -C "${REPO_ROOT}" rev-parse HEAD >/dev/null 2>&1; then
    COMMIT_SHA="$(git -C "${REPO_ROOT}" rev-parse HEAD)"
  else
    COMMIT_SHA="unknown"
  fi
fi

if [[ -z "${RUST_TOOLCHAIN_VER}" && -f "${REPO_ROOT}/rust-toolchain.toml" ]]; then
  RUST_TOOLCHAIN_VER="$(sed -n 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "${REPO_ROOT}/rust-toolchain.toml" | head -n 1)"
fi
RUST_TOOLCHAIN_VER="${RUST_TOOLCHAIN_VER:-1.100.1}"

if [[ -z "${SOURCE_EPOCH}" ]]; then
  if command -v git >/dev/null 2>&1 && git -C "${REPO_ROOT}" log -1 --format=%ct >/dev/null 2>&1; then
    SOURCE_EPOCH="$(git -C "${REPO_ROOT}" log -1 --format=%ct)"
  else
    SOURCE_EPOCH="0"
  fi
fi

if [[ -z "${RELEASE_DATE}" ]]; then
  RELEASE_DATE="$(python3 -c "import datetime,sys; print(datetime.datetime.fromtimestamp(int(sys.argv[1]), datetime.timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ'))" "${SOURCE_EPOCH}")"
fi

OUT_DIR="${OUT_DIR:-${REPO_ROOT}/distribution/release}"
mkdir -p "${OUT_DIR}"

export TZ=UTC
export LC_ALL=C
export SOURCE_DATE_EPOCH="${SOURCE_EPOCH}"
export CUPRUM_BUILD_COMMIT="${COMMIT_SHA}"
export CUPRUM_BUILD_CHANNEL="${CHANNEL}"

native_canonical_arch() {
  case "$(uname -m)" in
    x86_64|amd64) echo "amd64" ;;
    aarch64|arm64) echo "arm64" ;;
    *) echo "ERROR: Unsupported native host arch $(uname -m)" >&2; exit 2 ;;
  esac
}

clean_build_binaries() {
  local label="$1"
  local scratch="$2"
  local src_dir="${scratch}/src-${label}"
  local tgt_dir="${scratch}/target-${label}"
  mkdir -p "${src_dir}" "${tgt_dir}"
  tar -C "${REPO_ROOT}" \
    --exclude='.git' \
    --exclude='core/rust/target' \
    --exclude='distribution/release/*.tar.gz' \
    --exclude='distribution/release/*.sig' \
    -cf - core/rust workloads/profiles icon.png rust-toolchain.toml | tar -C "${src_dir}" -xf -

  local cargo_home_dir="${CARGO_HOME:-${HOME}/.cargo}"
  local remap_flags="--remap-path-prefix=${src_dir}=/cuprum-src --remap-path-prefix=${cargo_home_dir}=/cargo-home --remap-path-prefix=${tgt_dir}=/cuprum-target"
  (
    cd "${src_dir}"
    env \
      CARGO_INCREMENTAL=0 \
      CARGO_TARGET_DIR="${tgt_dir}" \
      RUSTFLAGS="${remap_flags}" \
      SOURCE_DATE_EPOCH="${SOURCE_EPOCH}" \
      CUPRUM_BUILD_COMMIT="${COMMIT_SHA}" \
      CUPRUM_BUILD_CHANNEL="${CHANNEL}" \
      cargo build --release --locked --manifest-path "${src_dir}/core/rust/Cargo.toml" -p ipc-server --bin cuprumd -p cuprum-cli --bin cuprum
  ) >&2
  echo "${tgt_dir}/release"
}

if [[ "${BUILD_NATIVE}" -eq 1 || ( "${VERIFY_REPRODUCIBLE}" -eq 1 && -z "${AMD64_BIN_DIR}" && -z "${ARM64_BIN_DIR}" ) ]]; then
  host_arch="$(native_canonical_arch)"
  REPRO_TMP="$(mktemp -d "${TMPDIR:-/tmp}/cuprum-repro.XXXXXX")"
  WORK_CLEANUP_DIRS+=("${REPRO_TMP}")
  bin_a="$(clean_build_binaries "a" "${REPRO_TMP}")"
  if [[ "${VERIFY_REPRODUCIBLE}" -eq 1 ]]; then
    bin_b="$(clean_build_binaries "b" "${REPRO_TMP}")"
    for bname in cuprum cuprumd; do
      sha_a="$(sha256sum "${bin_a}/${bname}" | awk '{print $1}')"
      sha_b="$(sha256sum "${bin_b}/${bname}" | awk '{print $1}')"
      if [[ "${sha_a}" != "${sha_b}" ]]; then
        echo "REPRODUCIBILITY FAILURE: ${bname} differs between clean builds (${sha_a} != ${sha_b})" >&2
        exit 30
      fi
    done
    REPRO_CHECKED=1
  fi
  if [[ "${host_arch}" == "amd64" ]]; then
    AMD64_BIN_DIR="${bin_a}"
  else
    ARM64_BIN_DIR="${bin_a}"
  fi
fi

build_arch_archive() {
  local arch="$1"
  local bin_dir="$2"
  local stage
  stage="$(mktemp -d)"
  WORK_CLEANUP_DIRS+=("${stage}")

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
  tar --sort=name --mtime="@${SOURCE_EPOCH}" --owner=0 --group=0 --numeric-owner -cf - -C "${stage}" cuprum | gzip -n > "${out_tar}"
  echo "${out_tar}"
}

ARTIFACTS_JSON=""
PROVENANCE_SUBJECTS=()
: > "${OUT_DIR}/checksums.txt"

target_triple_for_arch() {
  case "$1" in
    amd64) echo "x86_64-unknown-linux-gnu" ;;
    arm64) echo "aarch64-unknown-linux-gnu" ;;
    *) echo "unknown-unknown-linux-gnu" ;;
  esac
}

add_artifact_json() {
  local arch="$1"
  local filepath="$2"
  local fname size sha triple sig_name bundle_json
  fname="$(basename "${filepath}")"
  sig_name="${fname}.sig"
  triple="$(target_triple_for_arch "${arch}")"
  size="$(wc -c < "${filepath}" | tr -d '[:space:]')"
  sha="$(sha256sum "${filepath}" | awk '{print $1}')"
  echo "${sha}  ${fname}" >> "${OUT_DIR}/checksums.txt"
  openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/${sig_name}" "${filepath}"
  PROVENANCE_SUBJECTS+=("\"${fname}\"")
  bundle_json=""
  if [[ "${COSIGN_OIDC}" -eq 1 ]]; then
    bundle_json=", \"cosign_bundle\": \"${fname}.sigstore.json\""
  fi
  local entry
  entry="    \"${arch}\": {\"filename\": \"${fname}\", \"architecture\": \"${arch}\", \"target_triple\": \"${triple}\", \"os\": \"linux\", \"libc\": \"glibc\", \"rust_toolchain\": \"${RUST_TOOLCHAIN_VER}\", \"commit\": \"${COMMIT_SHA}\", \"build_timestamp\": \"${RELEASE_DATE}\", \"size_bytes\": ${size}, \"sha256\": \"${sha}\", \"signature_file\": \"${sig_name}\"${bundle_json}}"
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
  echo "ERROR: Supply --amd64-bin-dir, --arm64-bin-dir, or --build-native containing cuprum and cuprumd binaries." >&2
  exit 2
fi

cp "${REPO_ROOT}/distribution/windows/install.ps1" "${OUT_DIR}/install.ps1"
cp "${REPO_ROOT}/distribution/linux/install.sh" "${OUT_DIR}/install.sh"

# Generate validated CycloneDX 1.5 and SPDX 2.3 SBOMs excluding dev-only Cargo dependencies
CDX_FILE="${OUT_DIR}/sbom.cdx.json"
SPDX_FILE="${OUT_DIR}/sbom.spdx.json"
python3 - "${REPO_ROOT}" "${CDX_FILE}" "${SPDX_FILE}" "${VERSION}" "${RELEASE_DATE}" <<'PYEOF'
import json
import pathlib
import re
import subprocess
import sys
import uuid
from collections import deque

repo = pathlib.Path(sys.argv[1])
cdx_out = pathlib.Path(sys.argv[2])
spdx_out = pathlib.Path(sys.argv[3])
version = sys.argv[4]
release_date = sys.argv[5]

lock_hashes = {}
cargo_lock = repo / "core" / "rust" / "Cargo.lock"
if cargo_lock.exists():
    txt = cargo_lock.read_text(encoding="utf-8", errors="replace")
    for block in txt.split("[[package]]")[1:]:
        n_m = re.search(r'^name\s*=\s*"([^"]+)"', block, re.M)
        v_m = re.search(r'^version\s*=\s*"([^"]+)"', block, re.M)
        c_m = re.search(r'^checksum\s*=\s*"([^"]+)"', block, re.M)
        if n_m and v_m and c_m:
            lock_hashes[(n_m.group(1), v_m.group(1))] = c_m.group(1)

cdx_components = []
cdx_deps = []
spdx_packages = [
    {
        "SPDXID": "SPDXRef-Application-cuprum",
        "name": "cuprum",
        "versionInfo": version,
        "downloadLocation": "https://github.com/callmetechnophile/cuprum",
        "filesAnalyzed": False,
        "licenseConcluded": "Apache-2.0",
        "licenseDeclared": "Apache-2.0",
    }
]
spdx_rels = [
    {
        "spdxElementId": "SPDXRef-DOCUMENT",
        "relationshipType": "DESCRIBES",
        "relatedSpdxElement": "SPDXRef-Application-cuprum",
    }
]

def safe_spdx_id(prefix: str, name: str, ver: str) -> str:
    cleaned = re.sub(r"[^A-Za-z0-9.-]", "-", f"{prefix}-{name}-{ver}")
    return f"SPDXRef-{cleaned}"

manifest_toml = repo / "core" / "rust" / "Cargo.toml"
meta_used = False
if manifest_toml.exists():
    proc = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--manifest-path", str(manifest_toml)],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode == 0 and proc.stdout.strip():
        meta = json.loads(proc.stdout)
        meta_used = True
        pkg_by_id = {p["id"]: p for p in meta.get("packages", [])}
        node_by_id = {n["id"]: n for n in (meta.get("resolve") or {}).get("nodes", [])}
        workspace_members = set(meta.get("workspace_members", []))

        # Traverse ONLY normal + build dependency edges from workspace members (omit dev-only crates)
        reachable = set()
        queue = deque(workspace_members)
        edge_map = {}
        while queue:
            cur = queue.popleft()
            if cur in reachable:
                continue
            reachable.add(cur)
            node = node_by_id.get(cur, {})
            normal_children = []
            for dep in node.get("deps", []):
                dep_kinds = dep.get("dep_kinds", [])
                is_runtime_or_build = (not dep_kinds) or any(
                    (dk.get("kind") in (None, "build")) for dk in dep_kinds
                )
                if is_runtime_or_build:
                    cid = dep["pkg"]
                    normal_children.append(cid)
                    if cid not in reachable:
                        queue.append(cid)
            edge_map[cur] = sorted(set(normal_children))

        id_to_purl = {}
        id_to_spdx = {}
        for pid in sorted(reachable):
            p = pkg_by_id[pid]
            purl = f"pkg:cargo/{p['name']}@{p['version']}"
            id_to_purl[pid] = purl
            id_to_spdx[pid] = safe_spdx_id("Cargo", p["name"], p["version"])

        for pid in sorted(reachable):
            p = pkg_by_id[pid]
            purl = id_to_purl[pid]
            lic = p.get("license") or "NOASSERTION"
            comp = {
                "type": "library" if pid not in workspace_members else "application",
                "bom-ref": purl,
                "name": p["name"],
                "version": p["version"],
                "purl": purl,
            }
            if lic != "NOASSERTION":
                comp["licenses"] = [{"expression": lic}]
            chk = lock_hashes.get((p["name"], p["version"]))
            if chk:
                comp["hashes"] = [{"alg": "SHA-256", "content": chk}]
            cdx_components.append(comp)
            cdx_deps.append({
                "ref": purl,
                "dependsOn": [id_to_purl[c] for c in edge_map.get(pid, []) if c in id_to_purl],
            })

            spdx_id = id_to_spdx[pid]
            spdx_pkg = {
                "SPDXID": spdx_id,
                "name": p["name"],
                "versionInfo": p["version"],
                "downloadLocation": p.get("repository") or "https://crates.io",
                "filesAnalyzed": False,
                "licenseConcluded": lic,
                "licenseDeclared": lic,
                "externalRefs": [
                    {
                        "referenceCategory": "PACKAGE-MANAGER",
                        "referenceType": "purl",
                        "referenceLocator": purl,
                    }
                ],
            }
            if chk:
                spdx_pkg["checksums"] = [{"algorithm": "SHA256", "checksumValue": chk}]
            spdx_packages.append(spdx_pkg)
            if pid in workspace_members:
                spdx_rels.append({
                    "spdxElementId": "SPDXRef-Application-cuprum",
                    "relationshipType": "DEPENDS_ON",
                    "relatedSpdxElement": spdx_id,
                })
            for c in edge_map.get(pid, []):
                if c in id_to_spdx:
                    spdx_rels.append({
                        "spdxElementId": spdx_id,
                        "relationshipType": "DEPENDS_ON",
                        "relatedSpdxElement": id_to_spdx[c],
                    })

if not meta_used and cargo_lock.exists():
    for (name, ver), chk in sorted(lock_hashes.items()):
        purl = f"pkg:cargo/{name}@{ver}"
        cdx_components.append({
            "type": "library",
            "bom-ref": purl,
            "name": name,
            "version": ver,
            "purl": purl,
            "hashes": [{"alg": "SHA-256", "content": chk}],
        })
        cdx_deps.append({"ref": purl, "dependsOn": []})
        spdx_id = safe_spdx_id("Cargo", name, ver)
        spdx_packages.append({
            "SPDXID": spdx_id,
            "name": name,
            "versionInfo": ver,
            "downloadLocation": "https://crates.io",
            "filesAnalyzed": False,
            "licenseConcluded": "NOASSERTION",
            "licenseDeclared": "NOASSERTION",
            "checksums": [{"algorithm": "SHA256", "checksumValue": chk}],
            "externalRefs": [{"referenceCategory": "PACKAGE-MANAGER", "referenceType": "purl", "referenceLocator": purl}],
        })

py_lock = repo / "dependencies" / "python-requirements.lock"
if py_lock.exists():
    for raw in py_lock.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        spec = line.split("#", 1)[0].strip()
        if "==" in spec:
            pkg, pver = spec.split("==", 1)
            purl = f"pkg:pypi/{pkg.lower()}@{pver}"
            cdx_components.append({
                "type": "library",
                "bom-ref": purl,
                "name": pkg,
                "version": pver,
                "purl": purl,
            })
            cdx_deps.append({"ref": purl, "dependsOn": []})
            spdx_id = safe_spdx_id("PyPI", pkg, pver)
            spdx_packages.append({
                "SPDXID": spdx_id,
                "name": pkg,
                "versionInfo": pver,
                "downloadLocation": f"https://pypi.org/project/{pkg}/{pver}/",
                "filesAnalyzed": False,
                "licenseConcluded": "NOASSERTION",
                "licenseDeclared": "NOASSERTION",
                "externalRefs": [{"referenceCategory": "PACKAGE-MANAGER", "referenceType": "purl", "referenceLocator": purl}],
            })
            spdx_rels.append({
                "spdxElementId": "SPDXRef-Application-cuprum",
                "relationshipType": "RUNTIME_DEPENDENCY_OF",
                "relatedSpdxElement": spdx_id,
            })

app_ref = f"pkg:generic/cuprum@{version}"
bom = {
    "bomFormat": "CycloneDX",
    "specVersion": "1.5",
    "serialNumber": f"urn:uuid:{uuid.uuid5(uuid.NAMESPACE_URL, f'https://github.com/callmetechnophile/cuprum/releases/v{version}')}",
    "version": 1,
    "metadata": {
        "timestamp": release_date,
        "component": {
            "type": "application",
            "bom-ref": app_ref,
            "name": "cuprum",
            "version": version,
            "licenses": [{"expression": "Apache-2.0"}],
        },
    },
    "components": cdx_components,
    "dependencies": cdx_deps,
}
assert bom["bomFormat"] == "CycloneDX" and len(bom["components"]) > 0
cdx_out.write_text(json.dumps(bom, indent=2, sort_keys=True) + "\n", encoding="utf-8")

spdx = {
    "spdxVersion": "SPDX-2.3",
    "dataLicense": "CC0-1.0",
    "SPDXID": "SPDXRef-DOCUMENT",
    "name": f"cuprum-{version}",
    "documentNamespace": f"https://github.com/callmetechnophile/cuprum/spdx/v{version}",
    "creationInfo": {
        "created": release_date,
        "creators": ["Tool: cuprum-package-release"],
    },
    "packages": spdx_packages,
    "relationships": spdx_rels,
}
assert spdx["spdxVersion"] == "SPDX-2.3" and len(spdx["packages"]) > 1
spdx_out.write_text(json.dumps(spdx, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PYEOF

CDX_SHA="$(sha256sum "${CDX_FILE}" | awk '{print $1}')"
SPDX_SHA="$(sha256sum "${SPDX_FILE}" | awk '{print $1}')"
echo "${CDX_SHA}  sbom.cdx.json" >> "${OUT_DIR}/checksums.txt"
echo "${SPDX_SHA}  sbom.spdx.json" >> "${OUT_DIR}/checksums.txt"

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

REPRO_BOOL="false"
if [[ "${REPRO_CHECKED}" -eq 1 ]]; then
  REPRO_BOOL="true"
fi
SIG_ALG="rsa-sha256-x509"
COSIGN_BOOL="false"
if [[ "${COSIGN_OIDC}" -eq 1 ]]; then
  SIG_ALG="rsa-sha256+sigstore-cosign"
  COSIGN_BOOL="true"
fi
PROVENANCE_SUBJECTS+=("\"manifest.json\"" "\"checksums.txt\"" "\"sbom.cdx.json\"" "\"sbom.spdx.json\"" "\"install.sh\"" "\"install.ps1\"")
SUBJECTS_JSON="$(IFS=, ; echo "${PROVENANCE_SUBJECTS[*]}")"

cat > "${OUT_DIR}/manifest.json" <<EOF
{
  "schema_version": "1.0",
  "version": "${VERSION}",
  "channel": "${CHANNEL}",
  "release_date": "${RELEASE_DATE}",
  "commit": "${COMMIT_SHA}",
  "rust_toolchain": "${RUST_TOOLCHAIN_VER}",
  "source_date_epoch": ${SOURCE_EPOCH},
  "repository": "https://github.com/callmetechnophile/cuprum",
  "supported_debian_versions": ["debian-12-bookworm", "debian-13-trixie"],
  "supported_linux_families": ["debian", "ubuntu", "fedora", "rhel", "arch", "suse", "alpine", "gentoo"],
  "minimum_installer_version": "0.1.0",
  "signature_algorithm": "${SIG_ALG}",
  "signature_file": "manifest.json.sig",
  "reproducibility": {
    "double_build_checked": ${REPRO_BOOL},
    "cargo_locked": true
  },
  "signing": {
    "mechanism": "${SIG_ALG}",
    "trust_root": "release-cert.pem",
    "certificate_identity_pattern": "^https://github\\\\.com/callmetechnophile/cuprum/\\\\.github/workflows/release\\\\.yml@refs/tags/v.*$",
    "oidc_issuer": "https://token.actions.githubusercontent.com",
    "key_rotation_policy": "rotate-per-release-or-compromise",
    "revocation_policy": "reject-revoked-serials-and-unpinned-keys",
    "cosign_bundles_included": ${COSIGN_BOOL}
  },
  "sbom": {
    "filename": "sbom.cdx.json",
    "format": "CycloneDX-1.5",
    "sha256": "${CDX_SHA}",
    "signature_file": "sbom.cdx.json.sig",
    "spdx_filename": "sbom.spdx.json",
    "spdx_format": "SPDX-2.3",
    "spdx_sha256": "${SPDX_SHA}",
    "spdx_signature_file": "sbom.spdx.json.sig"
  },
  "provenance": {
    "slsa_version": "1.0",
    "builder_id": "https://github.com/callmetechnophile/cuprum/.github/workflows/release.yml",
    "attestation_subjects": [${SUBJECTS_JSON}]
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
openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/sbom.spdx.json.sig" "${OUT_DIR}/sbom.spdx.json"
openssl dgst -sha256 -sign "${SIGNING_KEY}" -out "${OUT_DIR}/checksums.txt.sig" "${OUT_DIR}/checksums.txt"

PUB_VERIFY_TMP="$(mktemp)"
WORK_CLEANUP_DIRS+=("${PUB_VERIFY_TMP}")
openssl x509 -in "${PUBLIC_CERT_PATH}" -pubkey -noout > "${PUB_VERIFY_TMP}"
for f in manifest.json install.sh install.ps1 sbom.cdx.json sbom.spdx.json checksums.txt; do
  openssl dgst -sha256 -verify "${PUB_VERIFY_TMP}" -signature "${OUT_DIR}/${f}.sig" "${OUT_DIR}/${f}" >/dev/null
done
if [[ -n "${AMD64_BIN_DIR}" ]]; then
  openssl dgst -sha256 -verify "${PUB_VERIFY_TMP}" -signature "${OUT_DIR}/cuprum-linux-amd64.tar.gz.sig" "${OUT_DIR}/cuprum-linux-amd64.tar.gz" >/dev/null
fi
if [[ -n "${ARM64_BIN_DIR}" ]]; then
  openssl dgst -sha256 -verify "${PUB_VERIFY_TMP}" -signature "${OUT_DIR}/cuprum-linux-arm64.tar.gz.sig" "${OUT_DIR}/cuprum-linux-arm64.tar.gz" >/dev/null
fi

if [[ "${COSIGN_OIDC}" -eq 1 ]]; then
  if ! command -v cosign >/dev/null 2>&1; then
    echo "SECURITY ERROR: --cosign-oidc requested but cosign is not installed." >&2
    exit 21
  fi
  for f in manifest.json checksums.txt sbom.cdx.json sbom.spdx.json install.sh install.ps1; do
    cosign sign-blob --yes --bundle "${OUT_DIR}/${f}.sigstore.json" "${OUT_DIR}/${f}"
  done
  if [[ -f "${OUT_DIR}/cuprum-linux-amd64.tar.gz" ]]; then
    cosign sign-blob --yes --bundle "${OUT_DIR}/cuprum-linux-amd64.tar.gz.sigstore.json" "${OUT_DIR}/cuprum-linux-amd64.tar.gz"
  fi
  if [[ -f "${OUT_DIR}/cuprum-linux-arm64.tar.gz" ]]; then
    cosign sign-blob --yes --bundle "${OUT_DIR}/cuprum-linux-arm64.tar.gz.sigstore.json" "${OUT_DIR}/cuprum-linux-arm64.tar.gz"
  fi
fi

cp "${PUBLIC_CERT_PATH}" "${OUT_DIR}/release-cert.pem"
echo "Signed and verified release manifest, CycloneDX + SPDX SBOMs, archives, installers, and pinned trust cert in ${OUT_DIR}"
