<#
.SYNOPSIS
    Cuprum standalone Windows PowerShell bootstrapper.
    Reuses or configures WSL2 Debian without installing Rust, Python, or compilers on Windows,
    verifies signed Linux releases cryptographically, installs inside Debian, and creates a thin Windows launcher.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$WslStorageRoot = "",
    [string]$DebianWorkspaceRoot = "",
    [string]$PackagesRoot = "D:\Packages",
    [string]$DistroName = "Debian",
    [string]$DebianRootfsPath = "",
    [string]$ReleaseDir = "",
    [string]$Version = "",
    [string]$CertPath = "",
    [string]$LauncherDir = "$env:LOCALAPPDATA\Cuprum\bin",
    [string]$Pod = "",
    [string[]]$Tools = @(),
    [switch]$DryRun,
    [switch]$NoElevate,
    [switch]$AuthorizeWslInstall,
    [switch]$AuthorizeDebianInstall,
    [switch]$NonInteractive,
    [switch]$Repair,
    [switch]$VerifyOnly,
    [switch]$SkipLauncherPath,
    [switch]$AllowUnsignedDev
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$canonicalInstaller = Join-Path $PSScriptRoot "..\..\installer\windows\Install-Cuprum.ps1"
if (-not $VerifyOnly -and -not $ReleaseDir -and -not $Version -and (Test-Path $canonicalInstaller)) {
    $fwd = @{
        PackagesRoot = $PackagesRoot
        DryRun       = [bool]$DryRun
        NoElevate    = [bool]$NoElevate
    }
    if ($DebianWorkspaceRoot) { $fwd.WorkspaceRoot = $DebianWorkspaceRoot }
    if ($WslStorageRoot) { $fwd.WslStorageRoot = $WslStorageRoot }
    if ($DebianRootfsPath) { $fwd.DebianTarballPath = $DebianRootfsPath }
    if ($Pod) { $fwd.Pod = $Pod }
    if ($Tools.Count -gt 0) { $fwd.Tools = $Tools }
    if ($AuthorizeDebianInstall) { $fwd.AuthorizeDebianInstall = $true }
    & $canonicalInstaller @fwd
    exit $LASTEXITCODE
}

$RepoSlug = if ($env:CUPRUM_RELEASE_REPO) { $env:CUPRUM_RELEASE_REPO } else { "callmetechnophile/cuprum" }
$StateDir = Join-Path $env:LOCALAPPDATA "Cuprum"
$CheckpointFile = Join-Path $StateDir "install-checkpoint.json"
$PinnedCertPem = if ($env:CUPRUM_PINNED_RELEASE_CERT_PEM) { $env:CUPRUM_PINNED_RELEASE_CERT_PEM } else { "" }

function Convert-ToWslPath {
    param([string]$WinPath)
    $resolved = [System.IO.Path]::GetFullPath($WinPath)
    if ($resolved -match "^([A-Za-z]):\\(.*)$") {
        $drive = $Matches[1].ToLower()
        $rest = ($Matches[2] -replace "\\", "/")
        return "/mnt/$drive/$rest"
    }
    throw "Cannot convert non-drive Windows path '$WinPath' to WSL /mnt/ path."
}

function Test-IsAdministrator {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($id)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Save-Checkpoint {
    param([string]$Stage, [hashtable]$Data = @{})
    New-Item -ItemType Directory -Force -Path $StateDir | Out-Null
    $payload = @{
        stage = $Stage
        updated_at = (Get-Date).ToUniversalTime().ToString("o")
        distro = $DistroName
        debian_workspace = $DebianWorkspaceRoot
    } + $Data
    $payload | ConvertTo-Json -Depth 4 | Set-Content -Path $CheckpointFile -Encoding UTF8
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

function Verify-SignedManifestAndArchive {
    param(
        [string]$ManifestPath,
        [string]$SignaturePath,
        [string]$ArtifactPath,
        [string]$TargetArch,
        [string]$TrustedCertPath,
        [string]$ExpectedVersion = "",
        [switch]$AllowUnsignedDevMode
    )
    if (-not $AllowUnsignedDevMode) {
        if (-not $TrustedCertPath -or -not (Test-Path $TrustedCertPath)) {
            throw "SECURITY ERROR: Trusted release verification certificate is missing ('$TrustedCertPath'). Refusing unauthenticated release."
        }
        if (-not (Test-Path $ManifestPath) -or -not (Test-Path $SignaturePath) -or -not (Test-Path $ArtifactPath)) {
            throw "ERROR: Missing manifest, signature, or release archive."
        }

        # Parse PEM or DER X.509 certificate in .NET Framework 4.8+ / .NET 6+ without third-party binaries
        $certRaw = [System.IO.File]::ReadAllText($TrustedCertPath)
        if ($certRaw -match "-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----") {
            $b64 = ($Matches[1] -replace "\s+", "")
            $certBytes = [Convert]::FromBase64String($b64)
            $cert = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new($certBytes)
        }
        else {
            $cert = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new($TrustedCertPath)
        }

        $rsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($cert)
        if (-not $rsa) {
            throw "SECURITY ERROR: Trusted certificate does not contain an RSA public key."
        }

        $manifestBytes = [System.IO.File]::ReadAllBytes($ManifestPath)
        $sigBytes = [System.IO.File]::ReadAllBytes($SignaturePath)
        $sigValid = $rsa.VerifyData(
            $manifestBytes,
            $sigBytes,
            [System.Security.Cryptography.HashAlgorithmName]::SHA256,
            [System.Security.Cryptography.RSASignaturePadding]::Pkcs1
        )
        if (-not $sigValid) {
            throw "SECURITY ERROR: Cryptographic signature verification FAILED for '$ManifestPath'."
        }
    }
    else {
        Write-Warning "DEVELOPMENT-ONLY UNSIGNED MODE ENABLED (-AllowUnsignedDev). Signature check bypassed for local test bundle."
        if (-not (Test-Path $ManifestPath) -or -not (Test-Path $ArtifactPath)) {
            throw "ERROR: Missing manifest or release archive."
        }
    }

    # Parse expected filename & SHA-256 ONLY AFTER cryptographic signature succeeds
    $manifestObj = (Get-Content -Raw -Path $ManifestPath -Encoding UTF8) | ConvertFrom-Json
    if ($ExpectedVersion -and ($manifestObj.version.TrimStart('v') -ne $ExpectedVersion.TrimStart('v'))) {
        throw "SECURITY ERROR: Release version mismatch (expected '$($ExpectedVersion.TrimStart('v'))', got '$($manifestObj.version)')."
    }
    if (-not $AllowUnsignedDevMode -and $manifestObj.signing) {
        if ($manifestObj.signing.oidc_issuer -and ($manifestObj.signing.oidc_issuer -ne "https://token.actions.githubusercontent.com")) {
            throw "SECURITY ERROR: Unexpected release signing issuer '$($manifestObj.signing.oidc_issuer)'."
        }
        if ($manifestObj.signing.certificate_identity_pattern -and ($manifestObj.signing.certificate_identity_pattern -notmatch "callmetechnophile/cuprum")) {
            throw "SECURITY ERROR: Unexpected certificate identity pattern '$($manifestObj.signing.certificate_identity_pattern)'."
        }
    }

    $artEntry = $manifestObj.artifacts.$TargetArch
    if (-not $artEntry) {
        throw "SECURITY ERROR: Authenticated manifest does not define artifact for architecture '$TargetArch'."
    }
    if ($artEntry.architecture -and ($artEntry.architecture -ne $TargetArch)) {
        throw "SECURITY ERROR: Manifest artifact architecture '$($artEntry.architecture)' mismatches target '$TargetArch'."
    }

    $actualFile = [System.IO.Path]::GetFileName($ArtifactPath)
    if ($actualFile -ne $artEntry.filename) {
        throw "SECURITY ERROR: Artifact filename '$actualFile' does not match authenticated manifest '$($artEntry.filename)'."
    }

    $sha256Hasher = [System.Security.Cryptography.SHA256]::Create()
    try {
        $artifactStream = [System.IO.File]::OpenRead($ArtifactPath)
        try {
            $hashBytes = $sha256Hasher.ComputeHash($artifactStream)
        }
        finally {
            $artifactStream.Dispose()
        }
    }
    finally {
        $sha256Hasher.Dispose()
    }
    $actualSha = ([System.BitConverter]::ToString($hashBytes) -replace "-", "").ToLower()
    $expectedSha = ([string]$artEntry.sha256).ToLower()
    if ($actualSha -ne $expectedSha) {
        throw "SECURITY ERROR: SHA-256 mismatch for '$actualFile' (expected $expectedSha, got $actualSha)."
    }

    $actualLen = (Get-Item $ArtifactPath).Length
    if ($artEntry.size_bytes -and ($actualLen -ne [int64]$artEntry.size_bytes)) {
        throw "SECURITY ERROR: Checksum / size mismatch for '$actualFile' (expected $($artEntry.size_bytes) bytes, got $actualLen)."
    }

    return [PSCustomObject]@{
        Version  = [string]$manifestObj.version
        Filename = $actualFile
        Sha256   = $actualSha
    }
}

# 1. Detect Windows version & architecture
$osVer = [System.Environment]::OSVersion.Version
$osArchRaw = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLower()
$targetArch = switch ($osArchRaw) {
    "x64"   { "amd64" }
    "amd64" { "amd64" }
    "arm64" { "arm64" }
    default { throw "Unsupported Windows architecture '$osArchRaw'. Supported: x64 (amd64), arm64." }
}
Write-Host "[1/8] Host Windows $($osVer.Major).$($osVer.Minor).$($osVer.Build) | Target Debian arch: $targetArch"

# Verification-only entrypoint for automated cryptographic tests without touching WSL2
$artifactName = "cuprum-linux-$targetArch.tar.gz"
$workTmp = Join-Path ([System.IO.Path]::GetTempPath()) ("cuprum-win-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $workTmp | Out-Null

try {
    if (-not $CertPath -and $PinnedCertPem) {
        $CertPath = Join-Path $workTmp "pinned-release-cert.pem"
        Set-Content -Path $CertPath -Value $PinnedCertPem -Encoding ASCII
    }

    $manifestFile = Join-Path $workTmp "manifest.json"
    $sigFile = Join-Path $workTmp "manifest.json.sig"
    $artifactFile = Join-Path $workTmp $artifactName

    if ($ReleaseDir) {
        Copy-Item (Join-Path $ReleaseDir "manifest.json") $manifestFile -Force
        Copy-Item (Join-Path $ReleaseDir "manifest.json.sig") $sigFile -Force
        Copy-Item (Join-Path $ReleaseDir $artifactName) $artifactFile -Force
    }
    elseif (-not $VerifyOnly) {
        $baseUrl = if ($Version) {
            "https://github.com/$RepoSlug/releases/download/v$($Version.TrimStart('v'))"
        }
        else {
            "https://github.com/$RepoSlug/releases/latest/download"
        }
        Write-Host "[2/8] Downloading signed manifest & Cuprum release from '$baseUrl'..."
        Invoke-WebRequest -Uri "$baseUrl/manifest.json" -OutFile $manifestFile -UseBasicParsing
        Invoke-WebRequest -Uri "$baseUrl/manifest.json.sig" -OutFile $sigFile -UseBasicParsing
        Invoke-WebRequest -Uri "$baseUrl/$artifactName" -OutFile $artifactFile -UseBasicParsing
    }

    $verified = Verify-SignedManifestAndArchive `
        -ManifestPath $manifestFile `
        -SignaturePath $sigFile `
        -ArtifactPath $artifactFile `
        -TargetArch $targetArch `
        -TrustedCertPath $CertPath `
        -ExpectedVersion $Version `
        -AllowUnsignedDevMode:$AllowUnsignedDev

    Write-Host "[2/8] Verified release v$($verified.Version) ($($verified.Filename), sha256=$($verified.Sha256))."
    if ($VerifyOnly) {
        return $verified
    }

    # 2. Check WSL2 availability
    $wslCmd = Get-Command wsl.exe -ErrorAction SilentlyContinue
    if (-not $wslCmd) {
        if (-not $AuthorizeWslInstall) {
            if ($NonInteractive) {
                throw "WSL2 is not installed on this Windows host. Re-run with -AuthorizeWslInstall to install WSL2 with explicit elevation."
            }
            $ans = Read-Host "WSL2 is not installed. Request Administrator permission to run 'wsl --install --no-distribution'? [y/N]"
            if ($ans -notmatch "^[Yy]$") {
                throw "WSL2 installation declined by user. Cuprum requires WSL2 + Debian on Windows."
            }
        }
        if ($PSCmdlet.ShouldProcess("WSL2", "Install WSL2 with explicit elevation")) {
            if (Test-IsAdministrator) {
                & wsl.exe --install --no-distribution
                if ($LASTEXITCODE -ne 0) { throw "wsl --install failed ($LASTEXITCODE)" }
            }
            else {
                Start-Process -FilePath "wsl.exe" -ArgumentList "--install --no-distribution" -Verb RunAs -Wait
            }
        }
    }

    # 3. Check & reuse existing compatible Linux WSL2 distribution without overwriting (Debian/Ubuntu/Fedora/Rocky/Alma/Arch/Alpine)
    $distros = Get-RegisteredWslDistros
    $compatible = $distros | Where-Object { $_.Name -eq $DistroName -and $_.Version -eq 2 } | Select-Object -First 1
    if (-not $compatible) {
        $compatible = $distros | Where-Object { $_.Name -match "^(Debian|Ubuntu|Fedora|Rocky|AlmaLinux|Arch|Alpine)" -and $_.Version -eq 2 } | Select-Object -First 1
    }

    if ($compatible) {
        $DistroName = $compatible.Name
        Write-Host "[3/8] Reusing existing compatible WSL2 Linux distribution '$DistroName' ($($compatible.BasePath))."
    }
    else {
        $defaultWslDir = if (Test-Path "D:\") { "D:\Electronics\wsl\debian13" } else { Join-Path $StateDir "wsl\debian13" }
        if (-not $WslStorageRoot) {
            $WslStorageRoot = if ($NonInteractive) { $defaultWslDir } else {
                $inp = Read-Host "Enter Windows directory for WSL2 Debian storage [$defaultWslDir]"
                if ($inp) { $inp } else { $defaultWslDir }
            }
        }
        if ($DebianRootfsPath) {
            if ($DebianRootfsPath -match "\.iso$") {
                throw "Refusing to import ISO '$DebianRootfsPath' into WSL2. Provide a verified Debian rootfs tarball (.tar, .tar.gz, .tar.xz, .wsl)."
            }
            if (-not $AuthorizeDebianInstall -and -not $NonInteractive) {
                $ans = Read-Host "Import Debian rootfs '$DebianRootfsPath' into '$WslStorageRoot'? [y/N]"
                if ($ans -notmatch "^[Yy]$") { throw "Debian installation declined." }
            }
            New-Item -ItemType Directory -Force -Path $WslStorageRoot | Out-Null
            & wsl.exe --import $DistroName $WslStorageRoot $DebianRootfsPath --version 2
            if ($LASTEXITCODE -ne 0) { throw "wsl --import failed ($LASTEXITCODE)" }
        }
        else {
            if (-not $AuthorizeDebianInstall -and -not $NonInteractive) {
                $ans = Read-Host "No Debian WSL2 found. Install official Debian WSL distro into '$DistroName'? [y/N]"
                if ($ans -notmatch "^[Yy]$") { throw "Debian WSL installation declined." }
            }
            & wsl.exe --install -d Debian
            if ($LASTEXITCODE -ne 0) { throw "wsl --install -d Debian failed ($LASTEXITCODE)" }
            $DistroName = "Debian"
        }
    }

    # 4. Ask user where Cuprum workspace should be stored inside Linux guest
    $defaultDebWs = if (Test-Path "D:\") { "/mnt/d/Electronics" } else { "~/Cuprum" }
    if (-not $DebianWorkspaceRoot) {
        $DebianWorkspaceRoot = if ($NonInteractive) { $defaultDebWs } else {
            $inp = Read-Host "Enter Cuprum workspace directory inside Linux guest '$DistroName' [$defaultDebWs]"
            if ($inp) { $inp } else { $defaultDebWs }
        }
    }
    Save-Checkpoint -Stage "wsl_ready"

    # 5. Delegate installation inside the WSL2 Linux guest using the verified local bundle
    Write-Host "[4/8] Provisioning Cuprum inside WSL2 Linux distribution '$DistroName'..."
    $wslBundleDir = Convert-ToWslPath $workTmp
    $wslCert = Convert-ToWslPath $CertPath

    $installShLocal = Join-Path $PSScriptRoot "..\linux\install.sh"
    $installShPath = Join-Path $workTmp "install.sh"
    if (Test-Path $installShLocal) {
        Copy-Item $installShLocal $installShPath -Force
    }
    else {
        $baseUrl = if ($Version) {
            "https://github.com/$RepoSlug/releases/download/v$($Version.TrimStart('v'))"
        }
        else {
            "https://github.com/$RepoSlug/releases/latest/download"
        }
        $installSigPath = Join-Path $workTmp "install.sh.sig"
        Invoke-WebRequest -Uri "$baseUrl/install.sh" -OutFile $installShPath -UseBasicParsing
        Invoke-WebRequest -Uri "$baseUrl/install.sh.sig" -OutFile $installSigPath -UseBasicParsing

        # Verify standalone install.sh cryptographically against the same trusted cert before running in WSL2
        $certRaw = [System.IO.File]::ReadAllText($CertPath)
        $cert = if ($certRaw -match "-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----") {
            [System.Security.Cryptography.X509Certificates.X509Certificate2]::new([Convert]::FromBase64String(($Matches[1] -replace "\s+", "")))
        } else {
            [System.Security.Cryptography.X509Certificates.X509Certificate2]::new($CertPath)
        }
        $rsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($cert)
        if (-not $rsa -or -not $rsa.VerifyData(
            [System.IO.File]::ReadAllBytes($installShPath),
            [System.IO.File]::ReadAllBytes($installSigPath),
            [System.Security.Cryptography.HashAlgorithmName]::SHA256,
            [System.Security.Cryptography.RSASignaturePadding]::Pkcs1
        )) {
            throw "SECURITY ERROR: Signature verification FAILED for downloaded 'install.sh'."
        }
    }

    function Escape-BashSingle { param([string]$s) return "'" + ($s -replace "'", "'\''") + "'" }
    $repairFlag = if ($Repair) { "--repair" } else { "" }
    $debCmd = "bash $(Escape-BashSingle "$wslBundleDir/install.sh") --workspace $(Escape-BashSingle $DebianWorkspaceRoot) --release-dir $(Escape-BashSingle $wslBundleDir) --cert $(Escape-BashSingle $wslCert) --non-interactive $repairFlag"
    $debB64 = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes("set -euo pipefail`n$debCmd`n"))
    & wsl.exe -d $DistroName -- bash -lc "echo '$debB64' | base64 -d | bash -s"
    if ($LASTEXITCODE -ne 0) {
        throw "Debian installation failed with exit code $LASTEXITCODE."
    }
    Save-Checkpoint -Stage "debian_installed"

    # 6. Install thin Windows launcher forwarding commands into Debian (zero Rust/Python required on Windows)
    Write-Host "[5/8] Creating Windows launcher at '$LauncherDir'..."
    New-Item -ItemType Directory -Force -Path $LauncherDir | Out-Null

    $winLauncherConfig = @{
        version = $verified.Version
        distro = $DistroName
        debian_workspace = $DebianWorkspaceRoot
        updated_at = (Get-Date).ToUniversalTime().ToString("o")
    }
    $winLauncherConfig | ConvertTo-Json | Set-Content -Path (Join-Path $StateDir "launcher.json") -Encoding UTF8

    $launcherPs1 = @'
<#
.SYNOPSIS
    Thin Windows Cuprum launcher delegating all execution strictly to Linux WSL2.
    Forwards arbitrary flags, spaces, quotes, Unicode, and metacharacters safely via Base64 argv.
#>
$ErrorActionPreference = "Stop"
$cfgPath = Join-Path $env:LOCALAPPDATA "Cuprum\launcher.json"
$distro = if ($env:CUPRUM_WSL_DISTRO) { $env:CUPRUM_WSL_DISTRO } else { "Debian" }
$ws = $env:CUPRUM_WORKSPACE_ROOT
if (Test-Path $cfgPath) {
    $cfg = Get-Content -Raw $cfgPath | ConvertFrom-Json
    if (-not $env:CUPRUM_WSL_DISTRO -and $cfg.distro) { $distro = [string]$cfg.distro }
    if (-not $ws -and $cfg.debian_workspace) { $ws = [string]$cfg.debian_workspace }
}
$CuprumArgs = @($args)
if (-not $CuprumArgs -or $CuprumArgs.Count -eq 0) {
    $CuprumArgs = @("status")
}
$cmdLines = New-Object System.Collections.Generic.List[string]
$cmdLines.Add("set -euo pipefail")
if ($ws) {
    $b64Ws = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($ws))
    $cmdLines.Add("export CUPRUM_WORKSPACE_ROOT=`"`$(printf '%s' '$b64Ws' | base64 -d)`"")
}
$argRefs = New-Object System.Collections.Generic.List[string]
$argUnsets = New-Object System.Collections.Generic.List[string]
for ($i = 0; $i -lt $CuprumArgs.Count; $i++) {
    $v = $CuprumArgs[$i]
    $vn = "__ca$i"
    if ($null -eq $v -or $v -eq "") {
        $cmdLines.Add("${vn}=''")
    }
    else {
        $b64v = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($v))
        $cmdLines.Add(('{0}="$(printf ''%s'' ''{1}'' | base64 -d)"' -f $vn, $b64v))
    }
    $argRefs.Add('"$' + $vn + '"')
    $argUnsets.Add($vn)
}
$cmdLines.Add("set -- " + ($argRefs -join " "))
$cmdLines.Add("unset " + ($argUnsets -join " "))
$cmdLines.Add('state_dir="${XDG_STATE_HOME:-$HOME/.local/state}/cuprum"; mkdir -p "$state_dir" && chmod 700 "$state_dir"')
$cmdLines.Add('if [ ! -S /run/cuprum/cuprum.sock ] && command -v cuprumd >/dev/null 2>&1; then nohup cuprumd >"$state_dir/cuprumd.log" 2>&1 & for _i in 1 2 3 4 5 6 7 8 9 10; do [ -S /run/cuprum/cuprum.sock ] && break; sleep 0.25; done; fi')
$cmdLines.Add('exec cuprum "$@"')
$script = ($cmdLines -join "`n")
$scriptB64 = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes("$script`n"))
if ($env:CUPRUM_LAUNCHER_DRY_RUN -eq "1") {
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    @{ distro = $distro; args = $CuprumArgs; script_b64 = $scriptB64; script = $script } | ConvertTo-Json -Depth 4
    exit 0
}
& wsl.exe -d $distro -- bash -lc "echo '$scriptB64' | base64 -d | bash -s"
exit $LASTEXITCODE
'@
    $launcherPs1Path = Join-Path $LauncherDir "cuprum.ps1"
    [System.IO.File]::WriteAllText($launcherPs1Path, ($launcherPs1 -replace "`r`n", "`n"), (New-Object System.Text.UTF8Encoding($false)))

    $cmdWrapper = "@echo off`r`npowershell.exe -NoProfile -ExecutionPolicy Bypass -File `"%~dp0cuprum.ps1`" %*`r`nexit /b %ERRORLEVEL%`r`n"
    Set-Content -Path (Join-Path $LauncherDir "cuprum.cmd") -Value $cmdWrapper -Encoding ASCII

    if (-not $SkipLauncherPath) {
        $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
        if (-not $userPath -or ($userPath -split ";" -notcontains $LauncherDir)) {
            $nextPath = if ($userPath) { "$userPath;$LauncherDir" } else { $LauncherDir }
            [Environment]::SetEnvironmentVariable("Path", $nextPath, "User")
            Write-Host "[6/8] Added '$LauncherDir' to user PATH (open a new terminal to use 'cuprum')."
        }
    }

    # 7. Run health verification through Windows launcher -> Debian daemon
    Write-Host "[7/8] Running 'cuprum doctor' inside Debian..."
    & powershell -NoProfile -ExecutionPolicy Bypass -File $launcherPs1Path doctor
    if ($LASTEXITCODE -ne 0) {
        throw "cuprum doctor failed inside Debian ($LASTEXITCODE)."
    }

    Remove-Item -Path $CheckpointFile -Force -ErrorAction SilentlyContinue
    Write-Host "[8/8] Cuprum v$($verified.Version) installed successfully! Run 'cuprum', 'cuprum doctor', 'cuprum status', or 'cuprum version'."
}
finally {
    Remove-Item -Path $workTmp -Recurse -Force -ErrorAction SilentlyContinue
}
