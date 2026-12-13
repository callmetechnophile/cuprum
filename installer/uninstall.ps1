<#
.SYNOPSIS
    Removes Cuprum runtime configuration and binaries while preserving user projects and simulation results.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$InstallRoot = "D:\Electronics"
)

$ErrorActionPreference = "Stop"

# Strict safety rule: never automatically delete user projects or simulation results.
$removablePaths = @(
    (Join-Path $InstallRoot "bin"),
    (Join-Path $InstallRoot "cache")
)

foreach ($path in $removablePaths) {
    if (Test-Path $path) {
        if ($PSCmdlet.ShouldProcess($path, "Remove Cuprum runtime/cache directory")) {
            Remove-Item -Recurse -Force -Path $path
        }
    }
}

Write-Host "Removed Cuprum runtime and cache directories under '$InstallRoot'."
Write-Host "Preserved user data directories: '$(Join-Path $InstallRoot "projects")' and '$(Join-Path $InstallRoot "results")'."
