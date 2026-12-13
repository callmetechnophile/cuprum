<#
.SYNOPSIS
    Installs Cuprum workstation directories under D:\Electronics and packages cache under D:\Packages,
    detects/reuses Debian 13 WSL2, and provisions Podman, Buildah, SQLite, and Python dependencies.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$InstallRoot = "D:\Electronics",
    [string]$PackagesRoot = "D:\Packages",
    [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$DebianTarballPath = ""
)

$ErrorActionPreference = "Stop"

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

$configureWsl = Join-Path $PSScriptRoot "configure-wsl.ps1"
& $configureWsl -InstallRoot $InstallRoot -DebianTarballPath $DebianTarballPath

# Copy registry manifests and schema to D:\Electronics\registry
$targetRegistry = Join-Path $InstallRoot "registry"
if ($PSCmdlet.ShouldProcess($targetRegistry, "Sync Cuprum registry schema and data")) {
    Copy-Item -Recurse -Force (Join-Path $RepoRoot "registry\*") $targetRegistry
}

Write-Host "Cuprum installation layout prepared under '$InstallRoot' with cache root '$PackagesRoot'."
Write-Host "Note: Never store caches on C:\; CARGO_HOME and PIP_CACHE_DIR are bound to '$PackagesRoot'."
