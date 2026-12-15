<#
.SYNOPSIS
    Cuprum Windows Administrator Bootstrapper (Phase 3–8 entry point).
    Elevates via UAC RunAs cleanly, verifies Windows 11 preflight, provisions Debian 13 WSL2
    with systemd, installs centralized common dependencies (APT + isolated Python venv),
    verifies Cuprum runtime health, and optionally resolves/verifies a selected pod.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$InstallRoot = "D:\Electronics",
    [string]$WorkspaceRoot = "",
    [string]$ProjectsRoot = "",
    [string]$ResultsRoot = "",
    [string]$PackagesRoot = "D:\Packages",
    [string]$RepoRoot = "",
    [string]$WslStorageRoot = "",
    [string]$DebianTarballPath = "",
    [string]$Pod = "",
    [string[]]$Tools = @(),
    [switch]$AuthorizeDebianInstall,
    [switch]$Uninstall,
    [switch]$PurgeUserData,
    [switch]$DryRun,
    [switch]$NoElevate
)

$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "InstallationLogger.ps1")
. (Join-Path $PSScriptRoot "Elevation.ps1")
. (Join-Path $PSScriptRoot "Preflight.ps1")
. (Join-Path $PSScriptRoot "WslProvisioner.ps1")
. (Join-Path $PSScriptRoot "DependencyResolver.ps1")
. (Join-Path $PSScriptRoot "PackageInstaller.ps1")
. (Join-Path $PSScriptRoot "Recovery.ps1")

if (-not $WorkspaceRoot) { $WorkspaceRoot = $InstallRoot }
if ($Tools.Count -eq 1 -and $Tools[0] -match ',') {
    $Tools = @($Tools[0] -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ -ne "" })
}
if (-not $RepoRoot) {
    if ($env:CUPRUM_HOME -and (Test-Path $env:CUPRUM_HOME)) {
        $RepoRoot = (Resolve-Path $env:CUPRUM_HOME).Path
    }
    else {
        $RepoRoot = (Split-Path -Parent (Split-Path -Parent $PSScriptRoot))
    }
}

$logPath = Initialize-CuprumInstallLog -LogDirectory (Join-Path $WorkspaceRoot "logs")

# 1. Administrator Elevation Check (UAC RunAs)
if (-not $DryRun -and -not $NoElevate -and -not (Test-CuprumIsAdministrator)) {
    Write-CuprumInstallLog -Level "INFO" -Component "elevation" -Message "Standard user context detected; requesting Windows Administrator elevation via UAC..."
    $elev = Invoke-CuprumElevatedSelf -ScriptPath $PSCommandPath -BoundParameters $PSBoundParameters -RemainingArgs $args
    if ($elev.Cancelled) {
        Write-CuprumInstallLog -Level "ERROR" -Component "elevation" -Message $elev.Message
        exit 5
    }
    if ($elev.ExitCode -ne 0) {
        Write-CuprumInstallLog -Level "ERROR" -Component "elevation" -Message $elev.Message
        exit $elev.ExitCode
    }
    Write-CuprumInstallLog -Level "PASS" -Component "elevation" -Message $elev.Message
    exit 0
}

if ($Uninstall) {
    $uRes = Uninstall-CuprumWorkstation -WorkspaceRoot $WorkspaceRoot -PurgeUserData:$PurgeUserData
    Write-CuprumInstallLog -Level "PASS" -Component "uninstall" -Message "Cuprum uninstalled cleanly (Preserved=$($uRes.PreservedDirectories -join ','))."
    exit 0
}

Write-CuprumInstallLog -Level "INFO" -Component "bootstrap" -Message "Cuprum Windows Administrator Installer started (RepoRoot='$RepoRoot', WorkspaceRoot='$WorkspaceRoot', PackagesRoot='$PackagesRoot')."

# 2. Windows 11 Host Preflight
$preflight = Get-CuprumWindowsPreflight -InstallRoot $InstallRoot
foreach ($chk in $preflight.Checks) {
    Write-CuprumInstallLog -Level $chk.Status -Component "preflight-$($chk.Name)" -Message $chk.Detail
}
if (-not $preflight.Passed) {
    Write-CuprumInstallLog -Level "FAIL" -Component "preflight" -Message "Mandatory Windows host preflight checks failed. Aborting installation."
    exit 10
}

# 3. Enable WSL2 features & Provision/Reuse Debian 13 (non-destructive)
$featRes = Enable-CuprumWsl2Features -DryRun:$DryRun
if ($featRes.RestartNeeded) {
    Save-CuprumInstallCheckpoint -WorkspaceRoot $WorkspaceRoot -Stage "pending_reboot_for_wsl_features"
    Write-CuprumInstallLog -Level "WARN" -Component "wsl" -Message "Windows WSL2 features enabled; a Windows restart is required before provisioning Debian 13."
    exit 3010
}

$wslRes = Ensure-CuprumDebian13Wsl2 `
    -InstallRoot $InstallRoot `
    -WslStorageRoot $WslStorageRoot `
    -DebianTarballPath $DebianTarballPath `
    -AuthorizeDebianInstall:$AuthorizeDebianInstall `
    -DryRun:$DryRun
Save-CuprumInstallCheckpoint -WorkspaceRoot $WorkspaceRoot -Stage "wsl_ready" -DistroName $wslRes.DistroName

Set-CuprumWslSystemdAndSubuid -DistroName $wslRes.DistroName -DryRun:$DryRun
Save-CuprumInstallCheckpoint -WorkspaceRoot $WorkspaceRoot -Stage "systemd_ready" -DistroName $wslRes.DistroName

# 4. Resolve & Install Centralized Common Foundation (APT + isolated /opt/cuprum/venv)
$commonDeps = Resolve-CuprumCommonDependencies -RepoRoot $RepoRoot
$commonOutcome = Install-CuprumCommonFoundation `
    -DistroName $wslRes.DistroName `
    -ResolvedCommon $commonDeps `
    -WorkspaceRoot $WorkspaceRoot `
    -PackagesRoot $PackagesRoot `
    -DryRun:$DryRun
Save-CuprumInstallCheckpoint -WorkspaceRoot $WorkspaceRoot -Stage "common_deps_ready" -DistroName $wslRes.DistroName

# 5. Optional Pod-Specific Resolution & Isolated Environment Setup
if ($Pod -or $Tools.Count -gt 0) {
    $targetPod = if ($Pod) { $Pod } else { "custom" }
    $podPlan = Resolve-CuprumPodDependencies -RepoRoot $RepoRoot -PodOrCategory $targetPod -RequestedTools $Tools
    Install-CuprumPodDependencies `
        -DistroName $wslRes.DistroName `
        -ResolvedPod $podPlan `
        -PackagesRoot $PackagesRoot `
        -DryRun:$DryRun
    Save-CuprumInstallCheckpoint -WorkspaceRoot $WorkspaceRoot -Stage "pod_deps_ready" -DistroName $wslRes.DistroName -SelectedPod $podPlan.PodImage
}

# 6. Write dynamic workspace configuration, ensure cuprum/cuprumd runtime, and run mandatory acceptance verification
if (-not $DryRun) {
    $cfgDir = Join-Path $WorkspaceRoot "config"
    New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
    $wsWsl = ConvertTo-CuprumWslPath -WinPath $WorkspaceRoot
    $projWsl = if ($ProjectsRoot) { ConvertTo-CuprumWslPath -WinPath $ProjectsRoot } else { "$wsWsl/projects" }
    $resWsl = if ($ResultsRoot) { ConvertTo-CuprumWslPath -WinPath $ResultsRoot } else { "$wsWsl/results" }
    $pkgWsl = ConvertTo-CuprumWslPath -WinPath $PackagesRoot
    $repoWsl = ConvertTo-CuprumWslPath -WinPath $RepoRoot
    $archStr = if ($env:PROCESSOR_ARCHITECTURE -match 'ARM64') { "arm64" } else { "amd64" }
    $distroPlatform = if ($wslRes.PSObject.Properties.Name -contains 'DistroId' -and $wslRes.DistroId) { $wslRes.DistroId } else { "debian" }
    $installYaml = @"
installation:
  version: "0.1.0"
  platform: $distroPlatform
  architecture: $archStr
  workspace:
    root: "$wsWsl"
    projects: "$projWsl"
    results: "$resWsl"
    registry: "$wsWsl/registry"
    metadata: "$wsWsl/metadata"
    backups: "$wsWsl/backups"
    cache: "$wsWsl/cache"
    packages_cache: "$pkgWsl"
  runtime:
    container_engine: podman
    image_builder: buildah
    rootless: true
    python_venv: "/opt/cuprum/venv"
  updates:
    application_updates: notify_only
    tool_version_discovery_days: 14
    tool_updates: user_authorized
"@
    [System.IO.File]::WriteAllText(
        (Join-Path $cfgDir "installation.yaml"),
        ($installYaml -replace "`r`n", "`n"),
        (New-Object System.Text.UTF8Encoding($false))
    )

    $runtimeSetupScript = @'
set -euo pipefail
REPO_WSL="${1:?missing repo wsl}"
WS_WSL="${2:?missing ws wsl}"
PKG_WSL="${3:?missing pkg wsl}"

if [ -x "${WS_WSL}/bin/cuprumd" ] && [ -x "${WS_WSL}/bin/cuprum" ]; then
  install -m 0755 "${WS_WSL}/bin/cuprumd" /usr/local/bin/cuprumd
  install -m 0755 "${WS_WSL}/bin/cuprum" /usr/local/bin/cuprum
elif [ ! -x /usr/local/bin/cuprumd ] || [ ! -x /usr/local/bin/cuprum ]; then
  if [ -f "${REPO_WSL}/installer/provision-linux.sh" ]; then
    CUPRUM_BUILD_FROM_SOURCE=1 bash "${REPO_WSL}/installer/provision-linux.sh" "${WS_WSL}" "${PKG_WSL}"
  elif [ -f "${REPO_WSL}/installer/provision-debian13.sh" ]; then
    CUPRUM_BUILD_FROM_SOURCE=1 bash "${REPO_WSL}/installer/provision-debian13.sh" "${REPO_WSL}" "${WS_WSL}" "${PKG_WSL}"
  else
    echo "ERROR: cuprum/cuprumd binaries missing and provisioner unavailable." >&2
    exit 14
  fi
fi

if ! /opt/cuprum/venv/bin/python -c "import cuprum_api" 2>/dev/null; then
  if [ -d "${REPO_WSL}/interfaces/python" ]; then
    PIP_CACHE_DIR="${PKG_WSL}/pip" /opt/cuprum/venv/bin/pip install --quiet --no-deps -e "${REPO_WSL}/interfaces/python"
  fi
fi

cp -rf "${REPO_WSL}/registry/." "${WS_WSL}/registry/"
if [ "$(ps -p 1 -o comm= 2>/dev/null || true)" = "systemd" ] && [ ! -f /etc/systemd/system/cuprumd.service ] && [ -f "${REPO_WSL}/installer/provision-debian13.sh" ]; then
  bash "${REPO_WSL}/installer/provision-debian13.sh" "${REPO_WSL}" "${WS_WSL}" "${PKG_WSL}"
fi
'@
    $rtRes = Invoke-CuprumWslBashScript -DistroName $wslRes.DistroName -ScriptText $runtimeSetupScript `
        -Arguments @($repoWsl, $wsWsl, $pkgWsl) -AsRoot
    if ($rtRes.ExitCode -ne 0) {
        Write-CuprumInstallLog -Level "FAIL" -Component "runtime-install" -Message "Failed installing Cuprum core binaries/runtime inside Debian: $($rtRes.Output)"
        exit 14
    }

    $podArg = if ($Pod) { $Pod } else { "" }
    $verifyScript = @'
set -euo pipefail
POD_NAME="${1:-}"
REPO_WSL="${2:-}"
WS_WSL="${3:-}"
export CUPRUM_HOME="${REPO_WSL}"
export CUPRUM_WORKSPACE_ROOT="${WS_WSL}"
export PATH="/usr/local/bin:/usr/bin:/bin:/usr/lib/wsl/lib:${PATH}"
podman unshare id >/dev/null
podman info --format '{{.Store.GraphDriverName}}' | grep -q 'overlay'
if ! command -v cuprum >/dev/null 2>&1; then
  echo "DOCTOR_BINARY_NOT_FOUND"
  exit 14
fi
DOC_JSON="$(cuprum doctor)"
PRE_JSON=""
if [ -n "$POD_NAME" ]; then
  PRE_JSON="$(cuprum preflight "$POD_NAME")"
fi
/opt/cuprum/venv/bin/python - "$DOC_JSON" "$PRE_JSON" <<'PYEOF'
import json, sys
for label, raw in [("doctor", sys.argv[1]), ("preflight", sys.argv[2])]:
    if not raw.strip():
        continue
    data = json.loads(raw)
    if data.get("overall_status") == "FAIL":
        raise SystemExit(f"{label} reported overall_status=FAIL: {raw}")
    for chk in data.get("checks", []):
        if chk.get("status") == "FAIL":
            raise SystemExit(f"{label} check failed: {chk}")
print("DOCTOR_AND_PREFLIGHT_VERIFIED")
PYEOF
'@
    $ver = Invoke-CuprumWslBashScript -DistroName $wslRes.DistroName -ScriptText $verifyScript -Arguments @($podArg, $repoWsl, $wsWsl)
    if ($ver.ExitCode -ne 0) {
        Write-CuprumInstallLog -Level "FAIL" -Component "acceptance" -Message "Post-install mandatory verification failed: $($ver.Output)"
        exit 14
    }
    Write-CuprumInstallLog -Level "PASS" -Component "acceptance" -Message "Verified rootless Podman userns, overlay storage driver, and `cuprum doctor` inside '$($wslRes.DistroName)'."
}

Clear-CuprumInstallCheckpoint -WorkspaceRoot $WorkspaceRoot
Write-CuprumInstallLog -Level "PASS" -Component "complete" -Message "Cuprum workstation installation ready. Log saved at '$logPath'."
exit 0
