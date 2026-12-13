<#
.SYNOPSIS
    Detects and configures a compatible Debian 13 (Trixie) Minimal WSL2 distribution for Cuprum
    without overwriting any existing WSL distribution.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$InstallRoot = "D:\Electronics",
    [string]$ProjectsRoot = "",
    [string]$ResultsRoot = "",
    [string]$WslStorageRoot = "",
    [string]$PackagesRoot = "D:\Packages",
    [string]$RepoRoot = "",
    [string]$PreferredDistroName = "Debian",
    [string]$DebianTarballPath = "",
    [switch]$AuthorizeDebianInstall
)

$ErrorActionPreference = "Stop"

function Resolve-CuprumRepoRoot {
    param([string]$Explicit)
    if ($Explicit -and (Test-Path $Explicit)) { return (Resolve-Path $Explicit).Path }
    if ($env:CUPRUM_HOME -and (Test-Path $env:CUPRUM_HOME)) { return (Resolve-Path $env:CUPRUM_HOME).Path }
    $gitRoot = (& git rev-parse --show-toplevel 2>$null)
    if ($LASTEXITCODE -eq 0 -and $gitRoot) { return (Resolve-Path $gitRoot.Trim()).Path }
    return (Split-Path -Parent $PSScriptRoot)
}

function Convert-ToWslPath {
    param([string]$WinPath)
    if ($WinPath -match "^([A-Za-z]):\\(.*)$") {
        $drive = $Matches[1].ToLower()
        $rest = ($Matches[2] -replace "\\", "/")
        return "/mnt/$drive/$rest"
    }
    throw "Cannot convert non-drive path '$WinPath' to WSL /mnt/ path."
}

function Get-RegisteredWslDistros {
    $lxssKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss"
    if (-not (Test-Path $lxssKey)) { return @() }
    $distros = @()
    foreach ($item in (Get-ChildItem -Path $lxssKey -ErrorAction SilentlyContinue)) {
        $props = Get-ItemProperty -Path $item.PSPath -ErrorAction SilentlyContinue
        if ($props.DistributionName) {
            $distros += [PSCustomObject]@{
                Name     = $props.DistributionName
                BasePath = $props.BasePath
                Version  = $props.Version
            }
        }
    }
    return $distros
}

$RepoRoot = Resolve-CuprumRepoRoot -Explicit $RepoRoot
$wslRoot = if ($WslStorageRoot) { $WslStorageRoot } else { Join-Path $InstallRoot "wsl\debian13" }
$existing = Get-RegisteredWslDistros
$compatible = $existing | Where-Object { $_.Name -match "^Debian" -and $_.Version -eq 2 } | Select-Object -First 1

if ($compatible) {
    Write-Host "Reusing existing compatible WSL2 Debian distribution '$($compatible.Name)' at '$($compatible.BasePath)'."
    $targetDistro = $compatible.Name
}
else {
    Write-Host "No compatible WSL2 Debian distribution registered."
    if ($AuthorizeDebianInstall -and $DebianTarballPath -and (Test-Path $DebianTarballPath)) {
        if ($DebianTarballPath -match "\.iso$") {
            throw "Cannot import an ISO directly into WSL2 ('$DebianTarballPath'). Supply a verified Debian 13 Minimal rootfs tarball (.tar, .tar.gz, .tar.xz, .wsl)."
        }
        if ($PSCmdlet.ShouldProcess($PreferredDistroName, "Import Debian 13 Minimal rootfs into $wslRoot")) {
            New-Item -ItemType Directory -Force -Path $wslRoot | Out-Null
            & wsl.exe --import $PreferredDistroName $wslRoot $DebianTarballPath --version 2
            if ($LASTEXITCODE -ne 0) { throw "wsl --import failed with exit code $LASTEXITCODE" }
            $targetDistro = $PreferredDistroName
        }
    }
    else {
        Write-Warning "Debian 13 WSL2 is absent. Pass -AuthorizeDebianInstall -DebianTarballPath <rootfs.tar.xz> or install Debian first."
        return
    }
}

if ($targetDistro -and $PSCmdlet.ShouldProcess($targetDistro, "Run Debian 13 provisioning script")) {
    $repoWsl = Convert-ToWslPath $RepoRoot
    $installWsl = Convert-ToWslPath $InstallRoot
    $packagesWsl = Convert-ToWslPath $PackagesRoot
    $projWsl = if ($ProjectsRoot) { Convert-ToWslPath $ProjectsRoot } else { "$installWsl/projects" }
    $resWsl = if ($ResultsRoot) { Convert-ToWslPath $ResultsRoot } else { "$installWsl/results" }
    & wsl.exe -d $targetDistro -- env "CUPRUM_WORKSPACE_ROOT=$installWsl" "CUPRUM_PROJECTS_ROOT=$projWsl" "CUPRUM_RESULTS_ROOT=$resWsl" bash "$repoWsl/installer/provision-debian13.sh" "$repoWsl" "$installWsl" "$packagesWsl"
    if ($LASTEXITCODE -ne 0) {
        throw "Debian 13 provisioning failed with exit code $LASTEXITCODE"
    }
}
