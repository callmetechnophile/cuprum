<#
.SYNOPSIS
    Checkpoint persistence, retry wrapper, and user-data-preserving uninstallation/recovery for Cuprum.
#>

function Get-CuprumCheckpointPath {
    param([Parameter(Mandatory = $true)][string]$WorkspaceRoot)
    return (Join-Path $WorkspaceRoot "metadata\installer-checkpoint.json")
}

function Save-CuprumInstallCheckpoint {
    param(
        [Parameter(Mandatory = $true)][string]$WorkspaceRoot,
        [Parameter(Mandatory = $true)][string]$Stage,
        [string]$DistroName = "Debian",
        [string]$SelectedPod = ""
    )
    $path = Get-CuprumCheckpointPath -WorkspaceRoot $WorkspaceRoot
    $dir = Split-Path -Parent $path
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $payload = [ordered]@{
        stage        = $Stage
        distro_name  = $DistroName
        selected_pod = $SelectedPod
        updated_at   = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    }
    ($payload | ConvertTo-Json -Depth 4) | Set-Content -Path $path -Encoding UTF8
}

function Get-CuprumInstallCheckpoint {
    param([Parameter(Mandatory = $true)][string]$WorkspaceRoot)
    $path = Get-CuprumCheckpointPath -WorkspaceRoot $WorkspaceRoot
    if (-not (Test-Path $path)) { return $null }
    try {
        return (Get-Content -Raw -Path $path | ConvertFrom-Json)
    }
    catch {
        return $null
    }
}

function Clear-CuprumInstallCheckpoint {
    param([Parameter(Mandatory = $true)][string]$WorkspaceRoot)
    $path = Get-CuprumCheckpointPath -WorkspaceRoot $WorkspaceRoot
    if (Test-Path $path) {
        Remove-Item -Force -Path $path -ErrorAction SilentlyContinue
    }
}

function Invoke-CuprumRetry {
    param(
        [Parameter(Mandatory = $true)][scriptblock]$Action,
        [int]$MaxAttempts = 3,
        [int]$DelaySeconds = 2,
        [string]$Label = "operation"
    )
    $lastErr = $null
    for ($attempt = 1; $attempt -le $MaxAttempts; $attempt++) {
        try {
            return & $Action
        }
        catch {
            $lastErr = $_
            if ($attempt -lt $MaxAttempts) {
                if (Get-Command Write-CuprumInstallLog -ErrorAction SilentlyContinue) {
                    Write-CuprumInstallLog -Level "WARN" -Component "recovery" -Message "Retryable failure in '$Label' (attempt $attempt/$MaxAttempts): $($_.Exception.Message)"
                }
                Start-Sleep -Seconds ($DelaySeconds * $attempt)
            }
        }
    }
    throw "Operation '$Label' failed after $MaxAttempts attempts: $lastErr"
}

function Uninstall-CuprumWorkstation {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param(
        [Parameter(Mandatory = $true)][string]$WorkspaceRoot,
        [switch]$PurgeUserData
    )
    $preservedDirs = @("projects", "results", "backups", "registry")
    $removeTargets = @(
        (Join-Path $WorkspaceRoot "bin"),
        (Join-Path $WorkspaceRoot "cache")
    )
    foreach ($t in $removeTargets) {
        if ((Test-Path $t) -and $PSCmdlet.ShouldProcess($t, "Remove Cuprum runtime directory")) {
            Remove-Item -Recurse -Force -Path $t
        }
    }
    Clear-CuprumInstallCheckpoint -WorkspaceRoot $WorkspaceRoot

    if ($env:LOCALAPPDATA) {
        $appBin = Join-Path $env:LOCALAPPDATA "Cuprum\bin"
        $launcherJson = Join-Path $env:LOCALAPPDATA "Cuprum\launcher.json"
        if ((Test-Path $appBin) -and $PSCmdlet.ShouldProcess($appBin, "Remove Windows launcher wrappers")) {
            Remove-Item -Recurse -Force -Path $appBin
        }
        if ((Test-Path $launcherJson) -and $PSCmdlet.ShouldProcess($launcherJson, "Remove launcher metadata")) {
            Remove-Item -Force -Path $launcherJson
        }
    }

    if ($PurgeUserData) {
        foreach ($d in $preservedDirs) {
            $full = Join-Path $WorkspaceRoot $d
            if ((Test-Path $full) -and $PSCmdlet.ShouldProcess($full, "Purge user data directory (-PurgeUserData)")) {
                Remove-Item -Recurse -Force -Path $full
            }
        }
    }
    return [PSCustomObject]@{
        WorkspaceRoot = $WorkspaceRoot
        UserDataPurged = [bool]$PurgeUserData
        PreservedDirectories = if ($PurgeUserData) { @() } else { $preservedDirs }
    }
}
