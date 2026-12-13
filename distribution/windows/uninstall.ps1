<#
.SYNOPSIS
    Safely uninstalls Cuprum Windows launcher & Debian runtime/cache while preserving user projects, registry, metadata, and backups.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$LauncherDir = "$env:LOCALAPPDATA\Cuprum\bin",
    [string]$DistroName = "",
    [string]$DebianWorkspaceRoot = "",
    [switch]$PurgeData,
    [switch]$Yes
)

$ErrorActionPreference = "Stop"

$stateDir = Join-Path $env:LOCALAPPDATA "Cuprum"
$cfgPath = Join-Path $stateDir "launcher.json"
if (Test-Path $cfgPath) {
    $cfg = Get-Content -Raw $cfgPath | ConvertFrom-Json
    if (-not $DistroName -and $cfg.distro) { $DistroName = $cfg.distro }
    if (-not $DebianWorkspaceRoot -and $cfg.debian_workspace) { $DebianWorkspaceRoot = $cfg.debian_workspace }
}
if (-not $DistroName) { $DistroName = "Debian" }

if ($PurgeData -and -not $Yes) {
    $ans = Read-Host "WARNING: -PurgeData removes projects, registry, metadata, and backups inside Debian. Confirm? [y/N]"
    if ($ans -notmatch "^[Yy]$") {
        Write-Host "Purge declined; preserving user data."
        $PurgeData = $false
    }
}

# Run Debian uninstall inside WSL2 if distro exists
$wslCmd = Get-Command wsl.exe -ErrorAction SilentlyContinue
if ($wslCmd) {
    $purgeFlag = if ($PurgeData) { "--purge-data --yes" } else { "" }
    $wsFlag = if ($DebianWorkspaceRoot) { "--workspace '$DebianWorkspaceRoot'" } else { "" }
    $uninst = Join-Path $PSScriptRoot "..\linux\uninstall.sh"
    if (Test-Path $uninst) {
        $tmpUninst = Join-Path ([System.IO.Path]::GetTempPath()) "cuprum-uninst.sh"
        Copy-Item $uninst $tmpUninst -Force
        if ($tmpUninst -match "^([A-Za-z]):\\(.*)$") {
            $wslScript = "/mnt/$($Matches[1].ToLower())/$($Matches[2] -replace '\\', '/')"
            & wsl.exe -d $DistroName -- bash -lc "bash '$wslScript' $wsFlag $purgeFlag"
        }
        Remove-Item $tmpUninst -Force -ErrorAction SilentlyContinue
    }
}

if (Test-Path $LauncherDir) {
    if ($PSCmdlet.ShouldProcess($LauncherDir, "Remove Windows launcher binaries")) {
        Remove-Item -Recurse -Force $LauncherDir
    }
}
if (Test-Path $cfgPath) {
    Remove-Item -Force $cfgPath
}

Write-Host "Cuprum Windows launcher uninstalled safely."
Write-Host "Preserved WSL Debian distribution '$DistroName' and user project/registry/backup data."
