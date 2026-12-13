<#
.SYNOPSIS
    Launches the Cuprum CLI or checks core daemon status inside Debian WSL2.
#>
[CmdletBinding()]
param(
    [string]$DistroName = "Debian",
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$CuprumArgs
)

$ErrorActionPreference = "Stop"

if (-not $CuprumArgs -or $CuprumArgs.Count -eq 0) {
    $CuprumArgs = @("health")
}

$joined = ($CuprumArgs | ForEach-Object { "'$($_ -replace "'", "'\''")'" }) -join " "
& wsl.exe -d $DistroName -- bash -lc "PYTHONPATH=/mnt/d/cuprum/interfaces/python:/mnt/d/cuprum python3 -m cli.main $joined"
exit $LASTEXITCODE
