<#
.SYNOPSIS
    Canonical delegating entrypoint forwarding to installer\windows\Install-Cuprum.ps1.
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
    [string]$Pod = "",
    [string[]]$Tools = @(),
    [switch]$AuthorizeDebianInstall,
    [switch]$DryRun,
    [switch]$NoElevate
)

$ErrorActionPreference = "Stop"

$canonical = Join-Path $PSScriptRoot "windows\Install-Cuprum.ps1"
if (-not (Test-Path $canonical)) {
    throw "Canonical Windows installer not found at '$canonical'."
}

$forward = @{
    InstallRoot   = $InstallRoot
    PackagesRoot  = $PackagesRoot
    DryRun        = ($DryRun -or [bool]$WhatIfPreference)
    NoElevate     = $NoElevate
}
if ($WorkspaceRoot) { $forward.WorkspaceRoot = $WorkspaceRoot }
if ($ProjectsRoot) { $forward.ProjectsRoot = $ProjectsRoot }
if ($ResultsRoot) { $forward.ResultsRoot = $ResultsRoot }
if ($WslStorageRoot) { $forward.WslStorageRoot = $WslStorageRoot }
if ($RepoRoot) { $forward.RepoRoot = $RepoRoot }
if ($DebianTarballPath) { $forward.DebianTarballPath = $DebianTarballPath }
if ($Pod) { $forward.Pod = $Pod }
if ($Tools.Count -gt 0) { $forward.Tools = $Tools }
if ($AuthorizeDebianInstall) { $forward.AuthorizeDebianInstall = $true }

& $canonical @forward
exit $LASTEXITCODE
