<#
.SYNOPSIS
    Full Cuprum workstation installer: host checks, D:\Electronics & D:\Packages setup,
    non-destructive Debian 13 WSL2 provisioning, Podman/Buildah/Python/cuprumd setup, and health check.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$InstallRoot = "D:\Electronics",
    [string]$PackagesRoot = "D:\Packages",
    [string]$RepoRoot = "",
    [string]$DebianTarballPath = "",
    [switch]$AuthorizeDebianInstall
)

$ErrorActionPreference = "Stop"

if (-not $RepoRoot) {
    if ($env:CUPRUM_HOME -and (Test-Path $env:CUPRUM_HOME)) {
        $RepoRoot = (Resolve-Path $env:CUPRUM_HOME).Path
    }
    else {
        $RepoRoot = (Split-Path -Parent $PSScriptRoot)
    }
}

Write-Host "Host OS: $([System.Environment]::OSVersion.VersionString) | Arch: $([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture)"
Write-Host "Cuprum RepoRoot: $RepoRoot"

$requiredDirs = @(
    $InstallRoot,
    (Join-Path $InstallRoot "projects"),
    (Join-Path $InstallRoot "cache"),
    (Join-Path $InstallRoot "podman\storage"),
    (Join-Path $InstallRoot "registry"),
    (Join-Path $InstallRoot "results"),
    (Join-Path $InstallRoot "logs"),
    (Join-Path $InstallRoot "bin"),
    $PackagesRoot,
    (Join-Path $PackagesRoot "cargo"),
    (Join-Path $PackagesRoot "pip"),
    (Join-Path $PackagesRoot "uv"),
    (Join-Path $PackagesRoot "downloads")
)

foreach ($dir in $requiredDirs) {
    if ($PSCmdlet.ShouldProcess($dir, "Create directory")) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
}

# Sync registry schema & manifests to D:\Electronics\registry
$targetRegistry = Join-Path $InstallRoot "registry"
if ($PSCmdlet.ShouldProcess($targetRegistry, "Sync Cuprum registry schema and data")) {
    Copy-Item -Recurse -Force (Join-Path $RepoRoot "registry\*") $targetRegistry
}

# Delegate WSL2 Debian 13 provisioning (reuses existing Debian without overwriting)
$configureWsl = Join-Path $PSScriptRoot "configure-wsl.ps1"
& $configureWsl `
    -InstallRoot $InstallRoot `
    -PackagesRoot $PackagesRoot `
    -RepoRoot $RepoRoot `
    -DebianTarballPath $DebianTarballPath `
    -AuthorizeDebianInstall:$AuthorizeDebianInstall

Write-Host "Cuprum installer completed setup for '$InstallRoot' (packages cache: '$PackagesRoot')."
