<#
.SYNOPSIS
    Canonical delegating uninstall entrypoint forwarding to installer\windows\Install-Cuprum.ps1 -Uninstall.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$InstallRoot = "D:\Electronics",
    [string]$WorkspaceRoot = "",
    [switch]$PurgeUserData
)

$ErrorActionPreference = "Stop"

$canonical = Join-Path $PSScriptRoot "windows\Install-Cuprum.ps1"
if (-not (Test-Path $canonical)) {
    throw "Canonical Windows installer not found at '$canonical'."
}

$ws = if ($WorkspaceRoot) { $WorkspaceRoot } else { $InstallRoot }
& $canonical -InstallRoot $InstallRoot -WorkspaceRoot $ws -Uninstall -PurgeUserData:$PurgeUserData -NoElevate -WhatIf:$WhatIfPreference
exit $LASTEXITCODE
