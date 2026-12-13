<#
.SYNOPSIS
    Full Cuprum workstation installer: host checks, D:\Electronics & D:\Packages setup,
    non-destructive Debian 13 WSL2 provisioning, Podman/Buildah/Python/cuprumd setup, and health check.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$InstallRoot = "D:\Electronics",
    [string]$WorkspaceRoot = "",
    [string]$ProjectsRoot = "",
    [string]$ResultsRoot = "",
    [string]$WslStorageRoot = "",
    [string]$PackagesRoot = "D:\Packages",
    [string]$RepoRoot = "",
    [string]$DebianTarballPath = "",
    [switch]$AuthorizeDebianInstall
)

$ErrorActionPreference = "Stop"

if (-not $WorkspaceRoot) { $WorkspaceRoot = $InstallRoot }
if (-not $ProjectsRoot) { $ProjectsRoot = (Join-Path $WorkspaceRoot "projects") }
if (-not $ResultsRoot) { $ResultsRoot = (Join-Path $WorkspaceRoot "results") }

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
    $WorkspaceRoot,
    $ProjectsRoot,
    $ResultsRoot,
    (Join-Path $WorkspaceRoot "cache"),
    (Join-Path $WorkspaceRoot "podman\storage"),
    (Join-Path $WorkspaceRoot "registry"),
    (Join-Path $WorkspaceRoot "backups"),
    (Join-Path $WorkspaceRoot "containers"),
    (Join-Path $WorkspaceRoot "metadata\sessions"),
    (Join-Path $WorkspaceRoot "metadata\events"),
    (Join-Path $WorkspaceRoot "metadata\tools"),
    (Join-Path $WorkspaceRoot "metadata\containers"),
    (Join-Path $WorkspaceRoot "logs"),
    (Join-Path $WorkspaceRoot "bin"),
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

# Sync registry schema & manifests to workspace registry
$targetRegistry = Join-Path $WorkspaceRoot "registry"
if ($PSCmdlet.ShouldProcess($targetRegistry, "Sync Cuprum registry schema and data")) {
    Copy-Item -Recurse -Force (Join-Path $RepoRoot "registry\*") $targetRegistry
}

# Delegate WSL2 Debian 13 provisioning (reuses existing Debian without overwriting)
$configureWsl = Join-Path $PSScriptRoot "configure-wsl.ps1"
& $configureWsl `
    -InstallRoot $WorkspaceRoot `
    -ProjectsRoot $ProjectsRoot `
    -ResultsRoot $ResultsRoot `
    -WslStorageRoot $WslStorageRoot `
    -PackagesRoot $PackagesRoot `
    -RepoRoot $RepoRoot `
    -DebianTarballPath $DebianTarballPath `
    -AuthorizeDebianInstall:$AuthorizeDebianInstall

Write-Host "Cuprum installer completed setup for '$WorkspaceRoot' (packages cache: '$PackagesRoot')."
