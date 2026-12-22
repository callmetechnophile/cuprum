#!/usr/bin/env bash
set -euo pipefail

# Builds a reproducible Debian binary package (.deb) from pre-built Linux
# cuprum and cuprumd ELF binaries without bundling Podman or proprietary tools.

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION=""
ARCH=""
BIN_DIR=""
OUT_DIR=""
DEPENDS="${CUPRUM_DEB_DEPENDS:-libc6 (>= 2.38), libgcc-s1, ca-certificates}"
SOURCE_EPOCH="${SOURCE_DATE_EPOCH:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="${2:?}"; shift 2 ;;
    --arch) ARCH="${2:?}"; shift 2 ;;
    --bin-dir) BIN_DIR="${2:?}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?}"; shift 2 ;;
    --depends) DEPENDS="${2:?}"; shift 2 ;;
    --source-date-epoch) SOURCE_EPOCH="${2:?}"; shift 2 ;;
    -h|--help)
      echo "Usage: build-deb.sh --version <ver> --arch <amd64|arm64> --bin-dir <dir> --out-dir <dir> [--depends <str>] [--source-date-epoch <sec>]"
      exit 0
      ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

VERSION="${VERSION#v}"
if [[ -z "${VERSION}" || -z "${ARCH}" || -z "${BIN_DIR}" || -z "${OUT_DIR}" ]]; then
  echo "ERROR: --version, --arch, --bin-dir, and --out-dir are required." >&2
  exit 2
fi

case "${ARCH}" in
  amd64) EXPECTED_ELF_MACHINE=62 ;;
  arm64) EXPECTED_ELF_MACHINE=183 ;;
  *)
    echo "ERROR: Unsupported Debian package architecture '${ARCH}' (expected amd64 or arm64)." >&2
    exit 2
    ;;
esac

for bin in cuprum cuprumd; do
  if [[ ! -f "${BIN_DIR}/${bin}" ]]; then
    echo "ERROR: Required ELF binary missing: '${BIN_DIR}/${bin}'" >&2
    exit 3
  fi
done

# Fail closed if ELF architecture mismatches requested Debian package arch.
python3 - "${BIN_DIR}" "${EXPECTED_ELF_MACHINE}" "${ARCH}" <<'PY'
import pathlib, struct, sys
bin_dir = pathlib.Path(sys.argv[1])
expected_machine = int(sys.argv[2])
arch = sys.argv[3]
for name in ("cuprum", "cuprumd"):
    data = (bin_dir / name).read_bytes()
    if len(data) < 20 or data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        raise SystemExit(f"SECURITY ERROR: {name} is not a 64-bit little-endian ELF binary")
    e_machine = struct.unpack("<H", data[18:20])[0]
    if e_machine != expected_machine:
        raise SystemExit(
            f"ARCHITECTURE ERROR: {name} ELF e_machine={e_machine} does not match Debian arch '{arch}' (expected {expected_machine})"
        )
PY

if [[ -z "${SOURCE_EPOCH}" ]]; then
  if command -v git >/dev/null 2>&1 && git -C "${REPO_ROOT}" log -1 --format=%ct >/dev/null 2>&1; then
    SOURCE_EPOCH="$(git -C "${REPO_ROOT}" log -1 --format=%ct)"
  else
    SOURCE_EPOCH="0"
  fi
fi

mkdir -p "${OUT_DIR}"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "${WORK_DIR}"' EXIT
STAGE="${WORK_DIR}/cuprum_${VERSION}_${ARCH}"

mkdir -p \
  "${STAGE}/DEBIAN" \
  "${STAGE}/usr/bin" \
  "${STAGE}/usr/share/cuprum/registry/data" \
  "${STAGE}/usr/share/cuprum/registry/schema" \
  "${STAGE}/usr/share/cuprum/workloads/profiles" \
  "${STAGE}/usr/lib/systemd/user" \
  "${STAGE}/usr/share/doc/cuprum"

install -m 0755 "${BIN_DIR}/cuprum" "${STAGE}/usr/bin/cuprum"
install -m 0755 "${BIN_DIR}/cuprumd" "${STAGE}/usr/bin/cuprumd"
install -m 0644 "${REPO_ROOT}/icon.png" "${STAGE}/usr/share/cuprum/icon.png"
cp -a "${REPO_ROOT}/registry/data/." "${STAGE}/usr/share/cuprum/registry/data/"
cp -a "${REPO_ROOT}/registry/schema/." "${STAGE}/usr/share/cuprum/registry/schema/"
cp -a "${REPO_ROOT}/workloads/profiles/." "${STAGE}/usr/share/cuprum/workloads/profiles/"
install -m 0644 "${REPO_ROOT}/packaging/debian/cuprumd.service" "${STAGE}/usr/lib/systemd/user/cuprumd.service"
install -m 0644 "${REPO_ROOT}/packaging/debian/copyright" "${STAGE}/usr/share/doc/cuprum/copyright"

# Enforce P0 boundary: never bundle container engines, host drivers, or proprietary installers inside the .deb.
for forbidden in podman buildah skopeo fuse-overlayfs nvidia-smi vivado quartus saleae; do
  if find "${STAGE}/usr" -iname "${forbidden}*" | grep -q .; then
    echo "POLICY ERROR: Forbidden bundled runtime/tool matching '${forbidden}' found in .deb staging tree." >&2
    exit 4
  fi
done

find "${STAGE}/usr" -type d -exec chmod 0755 {} +
find "${STAGE}/usr/share" -type f -exec chmod 0644 {} +
chmod 0644 "${STAGE}/usr/lib/systemd/user/cuprumd.service"

INSTALLED_SIZE="$(du -sk "${STAGE}/usr" | awk '{print $1}')"

python3 - "${REPO_ROOT}/packaging/debian/control.in" "${STAGE}/DEBIAN/control" "${VERSION}" "${ARCH}" "${DEPENDS}" "${INSTALLED_SIZE}" <<'PY'
import pathlib, sys
tpl = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
rendered = (
    tpl.replace("@VERSION@", sys.argv[3])
       .replace("@ARCH@", sys.argv[4])
       .replace("@DEPENDS@", sys.argv[5])
       .replace("@INSTALLED_SIZE@", sys.argv[6])
)
pathlib.Path(sys.argv[2]).write_text(rendered, encoding="utf-8", newline="\n")
PY
chmod 0644 "${STAGE}/DEBIAN/control"

for script in postinst prerm postrm; do
  tr -d '\r' < "${REPO_ROOT}/packaging/debian/${script}" > "${STAGE}/DEBIAN/${script}"
  chmod 0755 "${STAGE}/DEBIAN/${script}"
done

# Deterministic mtimes for reproducible .deb archive members.
find "${STAGE}" -exec touch -h -d "@${SOURCE_EPOCH}" {} +

DEB_NAME="cuprum_${VERSION}_${ARCH}.deb"
DEB_PATH="${OUT_DIR}/${DEB_NAME}"
SOURCE_DATE_EPOCH="${SOURCE_EPOCH}" dpkg-deb --build --root-owner-group -- "${STAGE}" "${DEB_PATH}"

DEB_SHA="$(sha256sum "${DEB_PATH}" | awk '{print $1}')"
printf '%s  %s\n' "${DEB_SHA}" "${DEB_NAME}" > "${DEB_PATH}.sha256"

# Collect runtime DT_NEEDED audit metadata when host architecture matches target.
HOST_DEB_ARCH="$(dpkg --print-architecture 2>/dev/null || echo unknown)"
LDD_JSON="[]"
if [[ "${HOST_DEB_ARCH}" == "${ARCH}" ]] && command -v readelf >/dev/null 2>&1; then
  LDD_JSON="$(python3 - "${BIN_DIR}/cuprum" "${BIN_DIR}/cuprumd" <<'PY'
import json, subprocess, sys
libs = set()
for p in sys.argv[1:]:
    out = subprocess.check_output(["readelf", "-d", p], text=True)
    for line in out.splitlines():
        if "(NEEDED)" in line and "[" in line and "]" in line:
            libs.add(line.split("[", 1)[1].split("]", 1)[0])
print(json.dumps(sorted(libs)))
PY
)"
fi

python3 - "${DEB_PATH}.metadata.json" "${DEB_NAME}" "${VERSION}" "${ARCH}" "${DEB_SHA}" "${DEPENDS}" "${INSTALLED_SIZE}" "${SOURCE_EPOCH}" "${LDD_JSON}" <<'PY'
import json, pathlib, sys
meta = {
    "package": "cuprum",
    "filename": sys.argv[2],
    "version": sys.argv[3],
    "architecture": sys.argv[4],
    "sha256": sys.argv[5],
    "depends": sys.argv[6],
    "installed_size_kb": int(sys.argv[7]),
    "source_date_epoch": int(sys.argv[8]),
    "dt_needed": json.loads(sys.argv[9]),
}
pathlib.Path(sys.argv[1]).write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")
PY

dpkg-deb -I "${DEB_PATH}" >/dev/null
dpkg-deb -c "${DEB_PATH}" >/dev/null
echo "Built reproducible package: ${DEB_PATH} (sha256=${DEB_SHA})"
