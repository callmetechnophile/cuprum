<#
.SYNOPSIS
    Dynamic Cuprum workstation launcher locating CUPRUM_HOME / workspace root and Debian WSL2 daemon.
    Avoids [CmdletBinding()]/named parameters so all CLI flags (-d, -v, etc.) forward verbatim via $args.
#>
$ErrorActionPreference = "Stop"

$DistroName = if ($env:CUPRUM_WSL_DISTRO) { $env:CUPRUM_WSL_DISTRO } else { "Debian" }
$CuprumArgs = @($args)
$launcherCfg = Join-Path $env:LOCALAPPDATA "Cuprum\launcher.json"
if (-not $env:CUPRUM_WSL_DISTRO -and (Test-Path $launcherCfg)) {
    $cfgTmp = Get-Content -Raw $launcherCfg | ConvertFrom-Json
    if ($cfgTmp.distro) { $DistroName = [string]$cfgTmp.distro }
}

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

function Convert-ToBashArgInit {
    param([string[]]$InputArgs)
    $lines = New-Object System.Collections.Generic.List[string]
    $refs = New-Object System.Collections.Generic.List[string]
    $unsets = New-Object System.Collections.Generic.List[string]
    for ($i = 0; $i -lt $InputArgs.Count; $i++) {
        $val = $InputArgs[$i]
        $varName = "__ca$i"
        if ($null -eq $val -or $val -eq "") {
            $lines.Add("${varName}=''")
        }
        else {
            $b64Val = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($val))
            $lines.Add(('{0}="$(printf ''%s'' ''{1}'' | base64 -d)"' -f $varName, $b64Val))
        }
        $refs.Add('"$' + $varName + '"')
        $unsets.Add($varName)
    }
    if ($refs.Count -gt 0) {
        $lines.Add("set -- " + ($refs -join " "))
        $lines.Add("unset " + ($unsets -join " "))
    }
    else {
        $lines.Add("set --")
    }
    return $lines
}

$repoWin = Resolve-CuprumHome
$exportHome = ""
if ($repoWin -and ($repoWin -match "^([A-Za-z]):\\(.*)$")) {
    $repoWsl = "/mnt/$($Matches[1].ToLower())/$($Matches[2] -replace '\\', '/')"
    $b64Home = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($repoWsl))
    $exportHome = "export CUPRUM_HOME=`"`$(printf '%s' '$b64Home' | base64 -d)`""
}
elseif ($env:CUPRUM_WORKSPACE_ROOT) {
    $b64Ws = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($env:CUPRUM_WORKSPACE_ROOT))
    $exportHome = "export CUPRUM_WORKSPACE_ROOT=`"`$(printf '%s' '$b64Ws' | base64 -d)`""
}
elseif (Test-Path $launcherCfg) {
    $cfg = Get-Content -Raw $launcherCfg | ConvertFrom-Json
    if ($cfg.debian_workspace) {
        $b64Ws = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes([string]$cfg.debian_workspace))
        $exportHome = "export CUPRUM_WORKSPACE_ROOT=`"`$(printf '%s' '$b64Ws' | base64 -d)`""
    }
}

if (-not $CuprumArgs -or $CuprumArgs.Count -eq 0) {
    $CuprumArgs = @("status")
}

$argInitLines = Convert-ToBashArgInit -InputArgs $CuprumArgs
$cmdLines = New-Object System.Collections.Generic.List[string]
$cmdLines.Add("set -euo pipefail")
if ($exportHome) { $cmdLines.Add($exportHome) }
foreach ($l in $argInitLines) { $cmdLines.Add($l) }
$cmdLines.Add('STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/cuprum"')
$cmdLines.Add('mkdir -p "$STATE_DIR" && chmod 700 "$STATE_DIR"')
$skipDaemonPrestart = $false
foreach ($arg in $CuprumArgs) {
    if ($arg -cin @("--activate", "shutdown", "status", "doctor", "--version", "-V", "version", "--help", "-h", "register", "uninstall")) {
        $skipDaemonPrestart = $true
        break
    }
}
if (-not $skipDaemonPrestart) {
    $cmdLines.Add('SOCK_PATH="${CUPRUM_SOCKET_PATH:-}"')
    $cmdLines.Add('if [ -z "$SOCK_PATH" ]; then')
    $cmdLines.Add('  if [ -S /run/cuprum/cuprum.sock ] || [ -w /run/cuprum ] || { [ ! -e /run/cuprum ] && [ -w /run ]; }; then')
    $cmdLines.Add('    SOCK_PATH=/run/cuprum/cuprum.sock')
    $cmdLines.Add('  elif [ -n "${XDG_RUNTIME_DIR:-}" ]; then')
    $cmdLines.Add('    SOCK_PATH="${XDG_RUNTIME_DIR}/cuprum/cuprum.sock"')
    $cmdLines.Add('  else')
    $cmdLines.Add('    SOCK_PATH="${STATE_DIR}/cuprum.sock"')
    $cmdLines.Add('  fi')
    $cmdLines.Add('fi')
    $cmdLines.Add('if [ ! -S "$SOCK_PATH" ] && command -v cuprumd >/dev/null 2>&1; then')
    $cmdLines.Add('  nohup cuprumd >"$STATE_DIR/cuprumd.log" 2>&1 &')
    $cmdLines.Add('  for _i in 1 2 3 4 5 6 7 8 9 10; do [ -S "$SOCK_PATH" ] && break; sleep 0.25; done')
    $cmdLines.Add('fi')
}
$cmdLines.Add('if command -v cuprum >/dev/null 2>&1; then')
$cmdLines.Add('  exec cuprum "$@"')
$cmdLines.Add('elif [ -n "${CUPRUM_WORKSPACE_ROOT:-}" ] && [ -x "${CUPRUM_WORKSPACE_ROOT}/bin/cuprum" ]; then')
$cmdLines.Add('  exec "${CUPRUM_WORKSPACE_ROOT}/bin/cuprum" "$@"')
$cmdLines.Add('else')
$cmdLines.Add("  echo 'ERROR: Rust cuprum CLI binary not found. Install Cuprum inside WSL2 Debian first.' >&2")
$cmdLines.Add('  exit 1')
$cmdLines.Add('fi')

$cmdLf = ($cmdLines -join "`n")
$b64 = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($cmdLf))
if ($env:CUPRUM_LAUNCHER_DRY_RUN -eq "1") {
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    $payload = @{
        distro = $DistroName
        args = $CuprumArgs
        script_b64 = $b64
        script = $cmdLf
    }
    $payload | ConvertTo-Json -Depth 4
    exit 0
}

$lxssKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss"
$hasDistro = $false
if (Test-Path $lxssKey) {
    foreach ($item in (Get-ChildItem -Path $lxssKey -ErrorAction SilentlyContinue)) {
        $props = Get-ItemProperty -Path $item.PSPath -ErrorAction SilentlyContinue
        if ($props.DistributionName -eq $DistroName) { $hasDistro = $true; break }
    }
}
if (-not $hasDistro) {
    Write-Error "WSL2 distribution '$DistroName' is not installed. Run .\installer\install.ps1 or set CUPRUM_WSL_DISTRO."
    exit 1
}

& wsl.exe -d $DistroName -- bash -lc "echo '$b64' | base64 -d | bash -s"
exit $LASTEXITCODE
