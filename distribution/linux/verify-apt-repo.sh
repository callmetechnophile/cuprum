#!/usr/bin/env bash
set -euo pipefail

# Builds a GPG-signed staging APT repository from built .deb artifacts and
# optionally verifies Signed-By APT installation, upgrade, removal, and purge
# inside real rootless Podman Debian/Ubuntu containers.

DEB_FILES=()
OLDER_DEB=""
OUT_DIR=""
CONTAINER_IMAGES=()
RUN_TAMPER_CHECK=1

while [[ $# -gt 0 ]]; do
  case "$1" in
    --deb) DEB_FILES+=("${2:?}"); shift 2 ;;
    --older-deb) OLDER_DEB="${2:?}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?}"; shift 2 ;;
    --container-image) CONTAINER_IMAGES+=("${2:?}"); shift 2 ;;
    --skip-tamper-check) RUN_TAMPER_CHECK=0; shift ;;
    -h|--help)
      echo "Usage: verify-apt-repo.sh --deb <pkg.deb> [--deb <other_arch.deb>] [--older-deb <n-1.deb>] --out-dir <repo_dir> [--container-image <img >]"
      exit 0
      ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

if [[ "${#DEB_FILES[@]}" -eq 0 || -z "${OUT_DIR}" ]]; then
  echo "ERROR: At least one --deb and --out-dir are required." >&2
  exit 2
fi

for tool in dpkg-deb apt-ftparchive gpg gzip sha256sum; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "ERROR: Missing required host tool '${tool}'." >&2
    exit 3
  fi
done

rm -rf "${OUT_DIR}"
mkdir -p "${OUT_DIR}/pool/main/c/cuprum"

ARCHES=()
for deb in "${DEB_FILES[@]}"; do
  test -f "${deb}" || { echo "ERROR: Missing deb '${deb}'" >&2; exit 3; }
  deb_arch="$(dpkg-deb -f "${deb}" Architecture)"
  mkdir -p "${OUT_DIR}/dists/stable/main/binary-${deb_arch}"
  cp -f "${deb}" "${OUT_DIR}/pool/main/c/cuprum/"
  if [[ ! " ${ARCHES[*]} " == *" ${deb_arch} "* ]]; then
    ARCHES+=("${deb_arch}")
  fi
done

(
  cd "${OUT_DIR}"
  for arch in "${ARCHES[@]}"; do
    pkg_dir="dists/stable/main/binary-${arch}"
    apt-ftparchive --arch "${arch}" packages pool/main > "${pkg_dir}/Packages"
    gzip -n -9 -c "${pkg_dir}/Packages" > "${pkg_dir}/Packages.gz"
  done

  ARCH_LIST="${ARCHES[*]}"
  cat > "${OUT_DIR}/apt-ftparchive.conf" <<EOF
APT::FTPArchive::Release {
  Origin "Cuprum";
  Label "Cuprum Staging";
  Suite "stable";
  Codename "stable";
  Architectures "${ARCH_LIST}";
  Components "main";
  Description "Cuprum staging APT repository";
};
EOF
  apt-ftparchive -c "${OUT_DIR}/apt-ftparchive.conf" release dists/stable > dists/stable/Release
  rm -f "${OUT_DIR}/apt-ftparchive.conf"
)

GPG_HOME="$(mktemp -d)"
chmod 0700 "${GPG_HOME}"
trap 'rm -rf "${GPG_HOME}"' EXIT

cat > "${GPG_HOME}/keygen.batch" <<'EOF'
%echo Generating ephemeral staging APT signing key
Key-Type: RSA
Key-Length: 3072
Name-Real: Cuprum Staging APT Signer
Name-Email: apt-staging@cuprum.invalid
Expire-Date: 1d
%no-protection
%commit
EOF

GNUPGHOME="${GPG_HOME}" gpg --batch --quiet --gen-key "${GPG_HOME}/keygen.batch"
GNUPGHOME="${GPG_HOME}" gpg --batch --yes --digest-algo SHA256 --clearsign -o "${OUT_DIR}/dists/stable/InRelease" "${OUT_DIR}/dists/stable/Release"
GNUPGHOME="${GPG_HOME}" gpg --batch --yes --digest-algo SHA256 -abs -o "${OUT_DIR}/dists/stable/Release.gpg" "${OUT_DIR}/dists/stable/Release"
GNUPGHOME="${GPG_HOME}" gpg --batch --yes --export -o "${OUT_DIR}/cuprum-archive-keyring.gpg"

# Verify repository signatures offline before running consumer checks.
GNUPGHOME="${GPG_HOME}" gpg --verify "${OUT_DIR}/dists/stable/InRelease"
GNUPGHOME="${GPG_HOME}" gpg --verify "${OUT_DIR}/dists/stable/Release.gpg" "${OUT_DIR}/dists/stable/Release"
echo "Signed and verified APT metadata in '${OUT_DIR}' (arches: ${ARCHES[*]})."

if [[ "${#CONTAINER_IMAGES[@]}" -gt 0 ]]; then
  command -v podman >/dev/null 2>&1 || { echo "ERROR: podman required for --container-image verification." >&2; exit 4; }
  HOST_DEB_ARCH="$(dpkg --print-architecture)"

  for img in "${CONTAINER_IMAGES[@]}"; do
    echo "=== Verifying clean APT install/upgrade/remove/purge in ${img} (${HOST_DEB_ARCH}) ==="
    OLDER_MOUNT=()
    OLDER_ENV=()
    if [[ -n "${OLDER_DEB}" && -f "${OLDER_DEB}" ]]; then
      OLDER_MOUNT=(-v "${OLDER_DEB}:/tmp/cuprum-older.deb:ro")
      OLDER_ENV=(-e "CUPRUM_OLDER_DEB=/tmp/cuprum-older.deb")
    fi

    podman run --rm \
      -v "${OUT_DIR}:/apt-repo:ro" \
      "${OLDER_MOUNT[@]}" \
      "${OLDER_ENV[@]}" \
      -e "RUN_TAMPER_CHECK=${RUN_TAMPER_CHECK}" \
      "${img}" bash -euo pipefail -c '
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -qq
        # Ensure ca-certificates available for package Depends
        apt-get install -y -qq --no-install-recommends ca-certificates useradd >/dev/null 2>&1 || apt-get install -y -qq --no-install-recommends ca-certificates >/dev/null

        if [ -n "${CUPRUM_OLDER_DEB:-}" ] && [ -f "${CUPRUM_OLDER_DEB}" ]; then
          dpkg -i "${CUPRUM_OLDER_DEB}" || apt-get install -f -y -qq
          /usr/bin/cuprum --version
        fi

        # Configure Signed-By scoped keyring (no deprecated apt-key)
        install -d -m 0755 /etc/apt/keyrings /etc/apt/sources.list.d
        cp /apt-repo/cuprum-archive-keyring.gpg /etc/apt/keyrings/cuprum-archive-keyring.gpg
        chmod 0644 /etc/apt/keyrings/cuprum-archive-keyring.gpg
        cat > /etc/apt/sources.list.d/cuprum.list <<EOF
deb [signed-by=/etc/apt/keyrings/cuprum-archive-keyring.gpg] file:///apt-repo stable main
EOF

        # Verify tampered APT Release fails fail-closed
        if [ "${RUN_TAMPER_CHECK}" = "1" ]; then
          rm -rf /tmp/bad-repo && cp -a /apt-repo /tmp/bad-repo
          printf "\n# tampered\n" >> /tmp/bad-repo/dists/stable/InRelease
          cat > /etc/apt/sources.list.d/cuprum-tamper.list <<EOF
deb [signed-by=/etc/apt/keyrings/cuprum-archive-keyring.gpg] file:///tmp/bad-repo stable main
EOF
          if apt-get update -o Dir::Etc::sourcelist=/etc/apt/sources.list.d/cuprum-tamper.list -o Dir::Etc::sourceparts=- 2>/dev/null; then
            echo "SECURITY ERROR: Tampered APT repository accepted!" >&2
            exit 99
          fi
          rm -rf /tmp/bad-repo /etc/apt/sources.list.d/cuprum-tamper.list
          echo "Negative control PASS: tampered InRelease rejected by apt-get."
        fi

        apt-get update -o Dir::Etc::sourcelist=/etc/apt/sources.list.d/cuprum.list -o Dir::Etc::sourceparts=-
        apt-get install -y --no-install-recommends cuprum

        test -x /usr/bin/cuprum
        test -x /usr/bin/cuprumd
        test -f /usr/share/cuprum/icon.png
        test -f /usr/share/cuprum/registry/data/electronics-tools.json
        test -f /usr/lib/systemd/user/cuprumd.service
        test "$(stat -c %u:%g /usr/bin/cuprum)" = "0:0"
        test "$(stat -c %a /usr/bin/cuprum)" = "755"

        # Verify zero root daemon spawned during package install
        if pgrep -x cuprumd >/dev/null 2>&1; then
          echo "SECURITY ERROR: cuprumd unexpectedly running as root after dpkg install!" >&2
          exit 98
        fi

        # Create unprivileged user workspace and test CLI/IPC lifecycle
        useradd -m -s /bin/bash cuprumtest
        su - cuprumtest <<'"'"'USEREOF'"'"'
          set -e
          mkdir -p "$HOME/Cuprum/projects"
          echo "keep-user-data" > "$HOME/Cuprum/projects/preserve-check.txt"
          cuprum --version
          cuprum architecture >/tmp/arch.json
          grep -q "\"architecture_consistent\": true" /tmp/arch.json
          cuprum platform >/tmp/platform.json
          cuprum --help >/dev/null
          test -x /usr/bin/cuprumd
          if command -v podman >/dev/null 2>&1 && command -v buildah >/dev/null 2>&1 && grep -qi "^ID=debian" /etc/os-release; then
            CUPRUM_WORKSPACE_ROOT="$HOME/Cuprum" cuprum --activate --no-graphics --json >/tmp/activate.json
            cat /tmp/activate.json
            CUPRUM_WORKSPACE_ROOT="$HOME/Cuprum" cuprum status
            CUPRUM_WORKSPACE_ROOT="$HOME/Cuprum" cuprum shutdown --no-backup || true
          else
            # Minimal or non-Tier-1 container MUST fail closed cleanly rather than falling back silently
            if CUPRUM_WORKSPACE_ROOT="$HOME/Cuprum" cuprum --activate --no-graphics --json >/tmp/activate.out 2>/tmp/activate.err; then
              echo "ERROR: cuprum --activate unexpectedly succeeded in minimal/non-Tier-1 container" >&2
              exit 97
            fi
            grep -Eqi "podman|authoritative execution environment" /tmp/activate.err
          fi
          CUPRUM_WORKSPACE_ROOT="$HOME/Cuprum" cuprum doctor >/dev/null
USEREOF

        # Package removal MUST preserve user project files
        apt-get remove -y cuprum
        test ! -e /usr/bin/cuprum
        test -f /home/cuprumtest/Cuprum/projects/preserve-check.txt
        grep -qx "keep-user-data" /home/cuprumtest/Cuprum/projects/preserve-check.txt

        # Clean reinstall and purge check
        apt-get install -y --no-install-recommends cuprum
        su - cuprumtest -c "cuprum --version"
        apt-get purge -y cuprum
        test ! -e /usr/bin/cuprum
        test -f /home/cuprumtest/Cuprum/projects/preserve-check.txt
        echo "ALL APT LIFECYCLE CHECKS PASSED IN THIS CONTAINER"
      '
  done
fi
