<#
.SYNOPSIS
    Dynamic Cuprum workstation launcher locating CUPRUM_HOME / Git root and Debian WSL2 daemon.
#>
[CmdletBinding(PositionalBinding = $false)]
param(
    [string]$DistroName = $(if ($env:CUPRUM_WSL_DISTRO) { $env:CUPRUM_WSL_DISTRO } else { "Debian" }),
    [Parameter(Position = 0, ValueFromRemainingArguments = $true)]
    [string[]]$CuprumArgs
)

$ErrorActionPreference = "Stop"

function Resolve-CuprumHome {
    if ($env:CUPRUM_HOME -and (Test-Path $env:CUPRUM_HOME)) {
        return (Resolve-Path $env:CUPRUM_HOME).Path
    }
    $gitRoot = (& git rev-parse --show-toplevel 2>$null)
    if ($LASTEXITCODE -eq 0 -and $gitRoot) {
        return (Resolve-Path $gitRoot.Trim()).Path
    }
    $fallback = (Split-Path -Parent $PSScriptRoot)
    if (Test-Path (Join-Path $fallback "registry\data\electronics-tools.json")) {
        return (Resolve-Path $fallback).Path
    }
    return ""
}

function Escape-BashSingle { param([string]$Value) return "'" + ($Value -replace "'", "'\''") + "'" }
$repoWin = Resolve-CuprumHome
$exportHome = ""
if ($repoWin -and ($repoWin -match "^([A-Za-z]):\\(.*)$")) {
    $repoWsl = "/mnt/$($Matches[1].ToLower())/$($Matches[2] -replace '\\', '/')"
    $exportHome = "export CUPRUM_HOME=$(Escape-BashSingle $repoWsl)"
}
else {
    $launcherCfg = Join-Path $env:LOCALAPPDATA "Cuprum\launcher.json"
    if (Test-Path $launcherCfg) {
        $cfg = Get-Content -Raw $launcherCfg | ConvertFrom-Json
        if ($cfg.debian_workspace) {
            $exportHome = "export CUPRUM_WORKSPACE_ROOT=$(Escape-BashSingle ([string]$cfg.debian_workspace))"
        }
    }
}

if (-not $CuprumArgs -or $CuprumArgs.Count -eq 0) {
    $CuprumArgs = @("status")
}

# Check if Debian WSL2 distro exists before invoking
$lxssKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss"
$hasDistro = $false
if (Test-Path $lxssKey) {
    foreach ($item in (Get-ChildItem -Path $lxssKey -ErrorAction SilentlyContinue)) {
        $props = Get-ItemProperty -Path $item.PSPath -ErrorAction SilentlyContinue
        if ($props.DistributionName -eq $DistroName) { $hasDistro = $true; break }
    }
}
if (-not $hasDistro) {
    Write-Error "WSL2 distribution '$DistroName' is not installed. Run .\installer\install.ps1 or pass -DistroName <name>."
    exit 1
}

$joined = ($CuprumArgs | ForEach-Object { "'$($_ -replace "'", "'\''")'" }) -join " "
$cmdLines = @(
    "set -euo pipefail"
    "$exportHome"
    "STATE_DIR=`"\${XDG_STATE_HOME:-\$HOME/.local/state}/cuprum`""
    "mkdir -p `"`$STATE_DIR`" && chmod 700 `"`$STATE_DIR`""
    "if [ ! -S /run/cuprum/cuprum.sock ] && command -v cuprumd >/dev/null 2>&1; then"
    "  nohup cuprumd >`"`$STATE_DIR/cuprumd.log`" 2>&1 &"
    "  for _i in 1 2 3 4 5 6 7 8 9 10; do [ -S /run/cuprum/cuprum.sock ] && break; sleep 0.25; done"
    "fi"
    "if command -v cuprum >/dev/null 2>&1; then"
    "  exec cuprum $joined"
    "elif [ -x /mnt/d/Electronics/bin/cuprum ]; then"
    "  exec /mnt/d/Electronics/bin/cuprum $joined"
    "else"
    "  echo 'ERROR: Rust cuprum CLI binary not found. Run ./installer/install.ps1 to build and install cuprum.' >&2"
    "  exit 1"
    "fi"
)
$cmdLf = ($cmdLines -join "`n")
$b64 = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($cmdLf))
& wsl.exe -d $DistroName -- bash -lc "echo '$b64' | base64 -d | bash -s"
exit $LASTEXITCODE
