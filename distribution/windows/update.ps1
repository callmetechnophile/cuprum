<#
.SYNOPSIS
    Cuprum Windows application updater (checks GitHub Releases independently of tool updates and asks confirmation).
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$ReleaseDir = "",
    [string]$CertPath = "",
    [switch]$Yes
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$RepoSlug = if ($env:CUPRUM_RELEASE_REPO) { $env:CUPRUM_RELEASE_REPO } else { "callmetechnophile/cuprum" }
$cfgPath = Join-Path $env:LOCALAPPDATA "Cuprum\launcher.json"
$installedVersion = "0.1.0"
$distro = "Debian"
$debWs = ""
if (Test-Path $cfgPath) {
    $cfg = Get-Content -Raw $cfgPath | ConvertFrom-Json
    if ($cfg.version) { $installedVersion = $cfg.version }
    if ($cfg.distro) { $distro = $cfg.distro }
    if ($cfg.debian_workspace) { $debWs = $cfg.debian_workspace }
}

Write-Host "Checking Cuprum application releases (currently installed: v$installedVersion)..."
$latestTag = $null
if ($ReleaseDir -and (Test-Path (Join-Path $ReleaseDir "manifest.json"))) {
    $m = Get-Content -Raw (Join-Path $ReleaseDir "manifest.json") | ConvertFrom-Json
    $latestTag = [string]$m.version
}
else {
    try {
        $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/$RepoSlug/releases/latest" -Headers @{ "Accept" = "application/vnd.github+json" }
        $latestTag = ([string]$rel.tag_name).TrimStart("v")
    }
    catch {
        Write-Warning "Unable to reach GitHub Releases ($RepoSlug): $($_.Exception.Message)"
        return
    }
}

if (-not $latestTag -or $latestTag -eq $installedVersion) {
    Write-Host "Cuprum application is already up to date (v$installedVersion)."
    return
}

Write-Host "New Cuprum application version available: v$latestTag (installed: v$installedVersion)."
if (-not $Yes) {
    $ans = Read-Host "Authorize upgrading Cuprum inside Debian to v$latestTag (user projects & data preserved)? [y/N]"
    if ($ans -notmatch "^[Yy]$") {
        Write-Host "Cuprum application upgrade cancelled by user."
        return
    }
}

$installer = Join-Path $PSScriptRoot "install.ps1"
& $installer `
    -DistroName $distro `
    -DebianWorkspaceRoot $debWs `
    -ReleaseDir $ReleaseDir `
    -CertPath $CertPath `
    -NonInteractive `
    -Repair
