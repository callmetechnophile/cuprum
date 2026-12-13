<#
.SYNOPSIS
    Windows Administrator privilege detection and UAC RunAs elevation with exact argument & exit-code preservation.
#>

function Test-CuprumIsAdministrator {
    if ($env:CUPRUM_MOCK_ADMIN -eq "1") { return $true }
    if ($env:CUPRUM_MOCK_ADMIN -eq "0") { return $false }
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Format-CuprumWindowsArg {
    param([string]$Value)
    if ($null -eq $Value) { return '""' }
    if ($Value -eq "") { return '""' }
    if ($Value -notmatch '[\s"]') { return $Value }
    $escaped = $Value -replace '(\\*)"', '$1$1\"'
    $escaped = $escaped -replace '(\\+)$', '$1$1'
    return '"' + $escaped + '"'
}

function Build-CuprumElevatedArguments {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ScriptPath,
        [hashtable]$BoundParameters = @{},
        [string[]]$RemainingArgs = @()
    )
    $tokens = @(
        "-NoProfile",
        "-ExecutionPolicy", "Bypass",
        "-File", (Format-CuprumWindowsArg $ScriptPath)
    )
    foreach ($key in ($BoundParameters.Keys | Sort-Object)) {
        $val = $BoundParameters[$key]
        if ($val -is [System.Management.Automation.SwitchParameter] -or $val -is [bool]) {
            if ([bool]$val) {
                $tokens += "-$key"
            }
        }
        elseif ($val -is [System.Array]) {
            $nonEmpty = @($val | Where-Object { $null -ne $_ -and "$_" -ne "" })
            if ($nonEmpty.Count -gt 0) {
                $tokens += "-$key"
                $formattedItems = @($nonEmpty | ForEach-Object { Format-CuprumWindowsArg "$_" })
                $tokens += ($formattedItems -join ",")
            }
        }
        elseif ($null -ne $val -and "$val" -ne "") {
            $tokens += "-$key"
            $tokens += (Format-CuprumWindowsArg "$val")
        }
    }
    foreach ($extra in $RemainingArgs) {
        if ($null -ne $extra -and "$extra" -ne "") {
            $tokens += (Format-CuprumWindowsArg "$extra")
        }
    }
    return ($tokens -join " ")
}

function Invoke-CuprumElevatedSelf {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ScriptPath,
        [hashtable]$BoundParameters = @{},
        [string[]]$RemainingArgs = @()
    )
    $psExe = (Get-Process -Id $PID).Path
    if (-not $psExe -or -not (Test-Path $psExe)) {
        $psExe = "powershell.exe"
    }
    $argString = Build-CuprumElevatedArguments -ScriptPath $ScriptPath -BoundParameters $BoundParameters -RemainingArgs $RemainingArgs
    $workDir = Split-Path -Parent $ScriptPath

    try {
        $proc = Start-Process -FilePath $psExe `
            -ArgumentList $argString `
            -WorkingDirectory $workDir `
            -Verb RunAs `
            -PassThru `
            -Wait
        if ($null -eq $proc) {
            return [PSCustomObject]@{
                Elevated = $false
                Cancelled = $false
                ExitCode = 1
                Message = "Elevated PowerShell process handle was not returned."
            }
        }
        return [PSCustomObject]@{
            Elevated = $true
            Cancelled = $false
            ExitCode = [int]$proc.ExitCode
            Message = "Elevated installer finished with exit code $($proc.ExitCode)."
        }
    }
    catch [System.ComponentModel.Win32Exception] {
        # ERROR_CANCELLED (1223): user clicked "No" / closed UAC prompt
        if ($_.Exception.NativeErrorCode -eq 1223) {
            return [PSCustomObject]@{
                Elevated = $false
                Cancelled = $true
                ExitCode = 5
                Message = "UAC Administrator elevation was cancelled by the user (ERROR_CANCELLED 1223). Cuprum installation aborted without modifying host features."
            }
        }
        return [PSCustomObject]@{
            Elevated = $false
            Cancelled = $false
            ExitCode = 1
            Message = "Elevation failed (Win32=$($_.Exception.NativeErrorCode)): $($_.Exception.Message)"
        }
    }
    catch {
        return [PSCustomObject]@{
            Elevated = $false
            Cancelled = ($_.Exception.Message -match "canceled|cancelled|1223")
            ExitCode = 5
            Message = "Elevation failed: $($_.Exception.Message)"
        }
    }
}
