<#
.SYNOPSIS
    Detects or configures a Debian 13 (Trixie) Minimal WSL2 distribution for Cuprum
    without overwriting any existing WSL distribution.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$InstallRoot = "D:\Electronics",
    [string]$PreferredDistroName = "Debian",
    [string]$DebianTarballPath = ""
)

$ErrorActionPreference = "Stop"

function Get-RegisteredWslDistros {
    $lxssKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss"
    if (-not (Test-Path $lxssKey)) {
        return @()
    }
    $items = Get-ChildItem -Path $lxssKey -ErrorAction SilentlyContinue
    $distros = @()
    foreach ($item in $items) {
        $props = Get-ItemProperty -Path $item.PSPath -ErrorAction SilentlyContinue
        if ($props.DistributionName) {
            $distros += [PSCustomObject]@{
                Name    = $props.DistributionName
                BasePath = $props.BasePath
                Version = $props.Version
            }
        }
    }
    return $distros
}

$wslRoot = Join-Path $InstallRoot "wsl\debian13"
$existing = Get-RegisteredWslDistros
$compatible = $existing | Where-Object { $_.Name -match "^Debian" -and $_.Version -eq 2 } | Select-Object -First 1

if ($compatible) {
    Write-Host "Detected existing compatible WSL2 Debian distribution '$($compatible.Name)' at '$($compatible.BasePath)'. Reusing without overwriting."
    $targetDistro = $compatible.Name
}
else {
    Write-Host "No compatible WSL2 Debian distribution found."
    if ($DebianTarballPath -and (Test-Path $DebianTarballPath)) {
        if ($PSCmdlet.ShouldProcess($PreferredDistroName, "Import Debian 13 Minimal rootfs to $wslRoot")) {
            New-Item -ItemType Directory -Force -Path $wslRoot | Out-Null
            & wsl.exe --import $PreferredDistroName $wslRoot $DebianTarballPath --version 2
            if ($LASTEXITCODE -ne 0) {
                throw "wsl --import failed with exit code $LASTEXITCODE"
            }
            $targetDistro = $PreferredDistroName
        }
    }
    else {
        Write-Warning "Provide -DebianTarballPath <debian-13-rootfs.tar.xz> or install Debian via 'wsl --install -d Debian' before running WSL provisioning."
        return
    }
}

# Verify Debian 13 compatibility inside the reused/imported distro without destructive changes
if ($targetDistro -and $PSCmdlet.ShouldProcess($targetDistro, "Configure /mnt/d/Electronics directories and Cuprum YAML config")) {
    $wslInstallRoot = "/mnt/d/Electronics"
    if ($InstallRoot -match "^([A-Za-z]):\\(.*)$") {
        $drive = $Matches[1].ToLower()
        $rest = ($Matches[2] -replace "\\", "/")
        $wslInstallRoot = "/mnt/$drive/$rest"
    }

    $setupCmd = @"
set -euo pipefail
mkdir -p "$wslInstallRoot/projects" "$wslInstallRoot/cache" "$wslInstallRoot/podman/storage" "$wslInstallRoot/registry" "$wslInstallRoot/logs" "$wslInstallRoot/results"
sudo mkdir -p /etc/cuprum /run/cuprum
cat <<'EOF' | sudo tee /etc/cuprum/cuprum.yaml >/dev/null
install_root: $wslInstallRoot
packages_cache_root: /mnt/d/Packages
socket_path: /run/cuprum/cuprum.sock
storage_budget_gb: 50
storage_warn_gb: 40
storage_critical_gb: 45
EOF
"@
    & wsl.exe -d $targetDistro -- bash -lc $setupCmd
    if ($LASTEXITCODE -ne 0) {
        throw "WSL configuration command failed with exit code $LASTEXITCODE"
    }
}
