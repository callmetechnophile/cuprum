<#
.SYNOPSIS
    Windows 11 host preflight verification (OS version, architecture, virtualization, disk space, WSL2 availability).
#>

function Test-CuprumWindowsOptionalFeature {
    param([Parameter(Mandatory = $true)][string]$FeatureName)
    if (Get-Command Get-WindowsOptionalFeature -ErrorAction SilentlyContinue) {
        try {
            $feat = Get-WindowsOptionalFeature -Online -FeatureName $FeatureName -ErrorAction Stop
            return ($feat.State -eq "Enabled")
        }
        catch {
            return $null
        }
    }
    return $null
}

function Get-CuprumWindowsPreflight {
    param(
        [string]$InstallRoot = "D:\Electronics",
        [int]$MinimumFreeGb = 15
    )

    $osVer = [System.Environment]::OSVersion.Version
    $osCaption = ""
    try {
        $osInfo = Get-CimInstance -ClassName Win32_OperatingSystem -ErrorAction Stop
        $osCaption = $osInfo.Caption
    }
    catch {
        $osCaption = [System.Environment]::OSVersion.VersionString
    }

    $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    $archSupported = ($arch -in @("X64", "Arm64"))

    $virtEnabled = $false
    $hypervisorPresent = $false
    try {
        $cs = Get-CimInstance -ClassName Win32_ComputerSystem -ErrorAction Stop
        $hypervisorPresent = [bool]$cs.HypervisorPresent
    }
    catch { }
    try {
        $cpu = Get-CimInstance -ClassName Win32_Processor -ErrorAction Stop | Select-Object -First 1
        $virtEnabled = [bool]$cpu.VirtualizationFirmwareEnabled
    }
    catch { }
    if ($hypervisorPresent) { $virtEnabled = $true }

    # Drive space validation
    $driveLetter = if ($InstallRoot -match "^([A-Za-z]):\\") { $Matches[1].ToUpper() } else { "D" }
    $psDrive = Get-PSDrive -Name $driveLetter -ErrorAction SilentlyContinue
    $freeBytes = if ($psDrive) { [int64]$psDrive.Free } else { 0 }
    $freeGb = [Math]::Round($freeBytes / 1GB, 2)
    $diskOk = ($null -ne $psDrive -and $freeBytes -ge ([int64]$MinimumFreeGb * 1GB))

    $wslCmd = Get-Command wsl.exe -ErrorAction SilentlyContinue
    $wslFeature = Test-CuprumWindowsOptionalFeature -FeatureName "Microsoft-Windows-Subsystem-Linux"
    $vmpFeature = Test-CuprumWindowsOptionalFeature -FeatureName "VirtualMachinePlatform"

    $checks = @(
        [PSCustomObject]@{
            Name   = "windows_os"
            Status = if ($osVer.Build -ge 22000) { "PASS" } elseif ($osVer.Build -ge 19041) { "WARNING" } else { "FAIL" }
            Detail = "$osCaption (Build $($osVer.Build))"
        },
        [PSCustomObject]@{
            Name   = "cpu_architecture"
            Status = if ($archSupported) { "PASS" } else { "FAIL" }
            Detail = $arch
        },
        [PSCustomObject]@{
            Name   = "hardware_virtualization"
            Status = if ($virtEnabled) { "PASS" } else { "WARNING" }
            Detail = "VirtualizationFirmwareEnabled=$virtEnabled HypervisorPresent=$hypervisorPresent"
        },
        [PSCustomObject]@{
            Name   = "disk_space"
            Status = if ($diskOk) { "PASS" } else { "FAIL" }
            Detail = "Drive ${driveLetter}: free=${freeGb}GB (required >= ${MinimumFreeGb}GB)"
        },
        [PSCustomObject]@{
            Name   = "wsl_binary"
            Status = if ($wslCmd) { "PASS" } else { "FAIL" }
            Detail = if ($wslCmd) { $wslCmd.Source } else { "wsl.exe missing" }
        },
        [PSCustomObject]@{
            Name   = "wsl_optional_features"
            Status = if ($wslFeature -eq $true -and $vmpFeature -eq $true) { "PASS" } elseif ($wslFeature -eq $false -or $vmpFeature -eq $false) { "WARNING" } else { "UNVERIFIED" }
            Detail = "WSL=$wslFeature VirtualMachinePlatform=$vmpFeature"
        }
    )

    $hasFail = ($checks | Where-Object { $_.Status -eq "FAIL" }).Count -gt 0
    return [PSCustomObject]@{
        Passed            = (-not $hasFail)
        Architecture      = $arch
        WindowsBuild      = $osVer.Build
        FreeGb            = $freeGb
        WslPresent        = [bool]$wslCmd
        FeaturesEnabled   = ($wslFeature -eq $true -and $vmpFeature -eq $true)
        Checks            = $checks
    }
}
