<#
.SYNOPSIS
    Idempotent Debian 13 WSL2 common and pod-specific package installer using APT and isolated venvs.
#>

function Install-CuprumCommonFoundation {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param(
        [Parameter(Mandatory = $true)][string]$DistroName,
        [Parameter(Mandatory = $true)]$ResolvedCommon,
        [Parameter(Mandatory = $true)][string]$WorkspaceRoot,
        [Parameter(Mandatory = $true)][string]$PackagesRoot,
        [switch]$DryRun
    )

    $wsWsl = ConvertTo-CuprumWslPath -WinPath $WorkspaceRoot
    $pkgWsl = ConvertTo-CuprumWslPath -WinPath $PackagesRoot
    $aptListStr = ($ResolvedCommon.AptPackages -join " ")
    $pyLockStr = ($ResolvedCommon.PythonLockSpecs -join " ")

    if ($DryRun) {
        Write-CuprumInstallLog -Level "INFO" -Component "package-installer" -Message "DryRun: would install missing APT packages ($aptListStr) and create isolated venv '$($ResolvedCommon.VenvPath)' with locked deps ($pyLockStr)."
        return [PSCustomObject]@{ InstalledCount = 0; ReusedCount = $ResolvedCommon.AptPackages.Count; VenvPath = $ResolvedCommon.VenvPath }
    }

    $installScript = @'
set -euo pipefail
WS_ROOT="${1:?missing ws root}"
PKG_ROOT="${2:?missing pkg root}"
APT_PKGS="${3:?missing apt list}"
PY_LOCK="${4:-}"
VENV_DIR="${5:-/opt/cuprum/venv}"

mkdir -p "${PKG_ROOT}/apt-cache/archives/partial" "${PKG_ROOT}/pip" "${PKG_ROOT}/uv" \
  "${WS_ROOT}/projects" "${WS_ROOT}/results" "${WS_ROOT}/backups" "${WS_ROOT}/registry" \
  "${WS_ROOT}/logs" "${WS_ROOT}/cache" "${WS_ROOT}/podman/storage" "${WS_ROOT}/containers/runroot" \
  "${WS_ROOT}/bin" "${WS_ROOT}/metadata/sessions" "${WS_ROOT}/metadata/events" "${WS_ROOT}/metadata/tools" "${WS_ROOT}/metadata/containers"

# 1. Check & install shared container runtime dependencies using the verified distro package manager
if command -v apt-get >/dev/null 2>&1; then
  MISSING_PKGS=""
  for pkg in $APT_PKGS; do
    if dpkg-query -W -f='${Status}\t${Version}\n' "$pkg" 2>/dev/null | grep -q '^install ok installed'; then
      VER="$(dpkg-query -W -f='${Version}' "$pkg" 2>/dev/null)"
      echo "PKG_PRESENT:${pkg}:${VER}"
    else
      MISSING_PKGS="${MISSING_PKGS} ${pkg}"
    fi
  done

  if [ -n "${MISSING_PKGS// }" ]; then
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      -o Dir::Cache::Archives="${PKG_ROOT}/apt-cache/archives" \
      $MISSING_PKGS
    for pkg in $MISSING_PKGS; do
      VER="$(dpkg-query -W -f='${Version}' "$pkg" 2>/dev/null || echo unknown)"
      echo "PKG_INSTALLED:${pkg}:${VER}"
    done
  fi
elif command -v dnf >/dev/null 2>&1; then
  dnf install -y podman buildah skopeo shadow-utils passt slirp4netns fuse-overlayfs sqlite python3 python3-pip git curl ca-certificates
  echo "PKG_INSTALLED:dnf-foundation:verified"
elif command -v pacman >/dev/null 2>&1; then
  pacman -Sy --noconfirm --needed podman buildah skopeo shadow passt slirp4netns fuse-overlayfs sqlite python python-pip git curl ca-certificates
  echo "PKG_INSTALLED:pacman-foundation:verified"
elif command -v zypper >/dev/null 2>&1; then
  zypper --non-interactive install --no-recommends podman buildah skopeo shadow passt slirp4netns fuse-overlayfs sqlite3 python3 python3-pip git curl ca-certificates
  echo "PKG_INSTALLED:zypper-foundation:verified"
elif command -v apk >/dev/null 2>&1; then
  apk add --no-cache podman buildah skopeo shadow shadow-uidmap slirp4netns fuse-overlayfs sqlite python3 py3-pip git curl ca-certificates
  echo "PKG_INSTALLED:apk-foundation:verified"
elif command -v emerge >/dev/null 2>&1; then
  emerge --noreplace --quiet app-containers/podman app-containers/buildah app-containers/skopeo sys-apps/shadow app-containers/slirp4netns sys-fs/fuse-overlayfs dev-db/sqlite dev-lang/python dev-vcs/git net-misc/curl
  echo "PKG_INSTALLED:emerge-foundation:verified"
else
  echo "ERROR: No supported package manager found in WSL Linux distribution." >&2
  exit 12
fi

# 2. Isolated PEP 668 compliant Python venv (/opt/cuprum/venv) - zero global system pip
if [ ! -x "${VENV_DIR}/bin/python" ]; then
  python3 -m venv "${VENV_DIR}"
fi
export PIP_CACHE_DIR="${PKG_ROOT}/pip"
for spec in $PY_LOCK; do
  PKG_NAME="${spec%%==*}"
  REQ_VER="${spec#*==}"
  CUR_VER="$("${VENV_DIR}/bin/python" -c "import importlib.metadata as m; print(m.version('${PKG_NAME}'))" 2>/dev/null || true)"
  if [ "$CUR_VER" = "$REQ_VER" ]; then
    echo "PY_PRESENT:${PKG_NAME}:${CUR_VER}"
  else
    "${VENV_DIR}/bin/pip" install --quiet --no-input "$spec"
    NEW_VER="$("${VENV_DIR}/bin/python" -c "import importlib.metadata as m; print(m.version('${PKG_NAME}'))" 2>/dev/null || echo "$REQ_VER")"
    echo "PY_INSTALLED:${PKG_NAME}:${NEW_VER}"
  fi
done

# 3. Rootless Podman storage configuration & verification (never overwrite with raw drvfs /mnt/* which breaks overlay)
mkdir -p /etc/containers
if [ ! -f /etc/containers/storage.conf ] || grep -q '/mnt/' /etc/containers/storage.conf 2>/dev/null; then
  cat > /etc/containers/storage.conf <<EOF
# Rootless Podman uses Linux native overlay for POSIX xattr/socket correctness.
[storage]
driver = "overlay"
runroot = "/run/containers/storage"
graphroot = "/var/lib/containers/storage"

[storage.options]
mount_program = "/usr/bin/fuse-overlayfs"
EOF
fi

podman --version
buildah --version
skopeo --version
sqlite3 --version
git --version
"${VENV_DIR}/bin/python" -c "import jsonschema, yaml, google.auth; print('COMMON_VENV_IMPORTS_OK')"
'@

    $res = Invoke-CuprumRetry -Label "Install-CuprumCommonFoundation" -MaxAttempts 2 -Action {
        $r = Invoke-CuprumWslBashScript -DistroName $DistroName -ScriptText $installScript `
            -Arguments @($wsWsl, $pkgWsl, $aptListStr, $pyLockStr, $ResolvedCommon.VenvPath) -AsRoot
        if ($r.ExitCode -ne 0) {
            throw "Common package install failed (exit=$($r.ExitCode)): $($r.Output)"
        }
        return $r
    }

    $installed = 0
    $present = 0
    foreach ($line in ($res.Output -split "`n")) {
        if ($line -match '^PKG_(PRESENT|INSTALLED):([^:]+):(.+)$') {
            $kind = if ($Matches[1] -eq "PRESENT") { $present++; "ALREADY_PRESENT" } else { $installed++; "INSTALLED" }
            Write-CuprumPackageLog -PackageName $Matches[2] -Version $Matches[3] -Source "debian-13-apt" -Status $kind
        }
        elseif ($line -match '^PY_(PRESENT|INSTALLED):([^:]+):(.+)$') {
            $kind = if ($Matches[1] -eq "PRESENT") { $present++; "ALREADY_PRESENT" } else { $installed++; "INSTALLED" }
            Write-CuprumPackageLog -PackageName $Matches[2] -Version $Matches[3] -Source "pypi-isolated-venv" -Status $kind
        }
    }

    Write-CuprumInstallLog -Level "PASS" -Component "package-installer" -Message "Common Debian foundation verified (installed=$installed, already_present=$present)."
    return [PSCustomObject]@{
        InstalledCount = $installed
        ReusedCount    = $present
        VenvPath       = $ResolvedCommon.VenvPath
        RawOutput      = $res.Output
    }
}

function Install-CuprumPodDependencies {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param(
        [Parameter(Mandatory = $true)][string]$DistroName,
        [Parameter(Mandatory = $true)]$ResolvedPod,
        [Parameter(Mandatory = $true)][string]$PackagesRoot,
        [string]$CuprumBin = "cuprum",
        [switch]$DryRun
    )
    if ($ResolvedPod.BlockedRestricted.Count -gt 0) {
        Write-CuprumInstallLog -Level "WARN" -Component "pod-installer" -Message "License-restricted tools excluded from automated pod setup: $($ResolvedPod.BlockedRestricted -join '; ')"
    }
    if ($DryRun) {
        Write-CuprumInstallLog -Level "INFO" -Component "pod-installer" -Message "DryRun: pod '$($ResolvedPod.PodImage)' closure=$($ResolvedPod.TransitiveToolClosure -join ',') venv=$($ResolvedPod.PodVenvPath)"
        return
    }

    $pkgWsl = ConvertTo-CuprumWslPath -WinPath $PackagesRoot
    $aptListStr = ($ResolvedPod.AptPackages -join " ")
    $pyLockStr = ($ResolvedPod.PythonLockSpecs -join " ")
    $podVenvScript = @'
set -euo pipefail
PKG_ROOT="${1:?missing pkg root}"
POD_VENV="${2:?missing pod venv}"
PY_LOCK="${3:-}"
APT_PKGS="${4:-}"

if [ -n "${APT_PKGS// }" ]; then
  if command -v apt-get >/dev/null 2>&1; then
    MISSING_POD_APTS=""
    for pkg in $APT_PKGS; do
      if ! dpkg-query -W -f='${Status}\n' "$pkg" 2>/dev/null | grep -q '^install ok installed'; then
        MISSING_POD_APTS="${MISSING_POD_APTS} ${pkg}"
      fi
    done
    if [ -n "${MISSING_POD_APTS// }" ]; then
      apt-get update -qq
      DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        -o Dir::Cache::Archives="${PKG_ROOT}/apt-cache/archives" \
        $MISSING_POD_APTS
    fi
  else
    echo "INFO: Host package manager is non-apt; pod-specific Debian APT packages ($APT_PKGS) remain container-isolated inside Podman OCI builds."
  fi
fi

if [ -n "${PY_LOCK// }" ]; then
  if [ ! -x "${POD_VENV}/bin/python" ]; then
    mkdir -p "$(dirname "${POD_VENV}")"
    python3 -m venv "${POD_VENV}"
  fi
  export PIP_CACHE_DIR="${PKG_ROOT}/pip"
  for spec in $PY_LOCK; do
    PKG_NAME="${spec%%==*}"
    REQ_VER="${spec#*==}"
    CUR_VER="$("${POD_VENV}/bin/python" -c "import importlib.metadata as m; print(m.version('${PKG_NAME}'))" 2>/dev/null || true)"
    if [ "$CUR_VER" = "$REQ_VER" ]; then
      echo "PY_PRESENT:${PKG_NAME}:${CUR_VER}"
    else
      "${POD_VENV}/bin/pip" install --quiet --no-input "$spec"
      echo "PY_INSTALLED:${PKG_NAME}:${REQ_VER}"
    fi
  done
fi
'@
    $vres = Invoke-CuprumWslBashScript -DistroName $DistroName -ScriptText $podVenvScript `
        -Arguments @($pkgWsl, $ResolvedPod.PodVenvPath, $pyLockStr, $aptListStr) -AsRoot
    if ($vres.ExitCode -ne 0) {
        throw "Pod venv isolation setup failed for '$($ResolvedPod.PodImage)': $($vres.Output)"
    }
    Write-CuprumInstallLog -Level "PASS" -Component "pod-installer" -Message "Prepared isolated Python environment '$($ResolvedPod.PodVenvPath)' for pod '$($ResolvedPod.PodImage)'."
}
