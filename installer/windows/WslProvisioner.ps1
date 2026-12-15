<#
.SYNOPSIS
    Non-destructive WSL2 Debian 13 provisioning, Windows feature configuration, systemd enablement, and rootless subuid setup.
#>

function ConvertTo-CuprumWslPath {
    param([Parameter(Mandatory = $true)][string]$WinPath)
    if ($WinPath -match "^([A-Za-z]):\\(.*)$") {
        $drive = $Matches[1].ToLower()
        $rest = ($Matches[2] -replace "\\", "/")
        return "/mnt/$drive/$rest"
    }
    throw "Cannot convert non-drive Windows path '$WinPath' to WSL path."
}

function Get-CuprumRegisteredWslDistros {
    $lxssKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss"
    if (-not (Test-Path $lxssKey)) { return @() }
    $distros = @()
    foreach ($item in (Get-ChildItem -Path $lxssKey -ErrorAction SilentlyContinue)) {
        $props = Get-ItemProperty -Path $item.PSPath -ErrorAction SilentlyContinue
        if ($props.DistributionName) {
            $distros += [PSCustomObject]@{
                Name     = [string]$props.DistributionName
                BasePath = [string]$props.BasePath
                Version  = [int]$props.Version
            }
        }
    }
    return $distros
}

function Enable-CuprumWsl2Features {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param([switch]$DryRun)
    $needsReboot = $false
    $isAdmin = if (Get-Command Test-CuprumIsAdministrator -ErrorAction SilentlyContinue) { Test-CuprumIsAdministrator } else { $false }
    if (-not $isAdmin -and (Get-Command wsl.exe -ErrorAction SilentlyContinue)) {
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try {
            $null = & wsl.exe --status 2>$null
            $wslOk = ($LASTEXITCODE -eq 0)
        }
        finally {
            $ErrorActionPreference = $prevEap
        }
        $distros = Get-CuprumRegisteredWslDistros
        if ($wslOk -and $distros.Count -gt 0) {
            Write-CuprumInstallLog -Level "PASS" -Component "wsl" -Message "WSL2 host features active (verified via non-elevated wsl.exe --status and registered distros)."
            return [PSCustomObject]@{ RestartNeeded = $false }
        }
    }
    foreach ($feat in @("Microsoft-Windows-Subsystem-Linux", "VirtualMachinePlatform")) {
        $enabled = $false
        if (Get-Command Get-WindowsOptionalFeature -ErrorAction SilentlyContinue) {
            try {
                $cur = Get-WindowsOptionalFeature -Online -FeatureName $feat -ErrorAction Stop
                $enabled = ($cur.State -eq "Enabled")
            }
            catch { }
        }
        if (-not $enabled) {
            if ($DryRun) {
                Write-CuprumInstallLog -Level "INFO" -Component "wsl" -Message "DryRun: would enable Windows optional feature '$feat'."
                continue
            }
            if ($PSCmdlet.ShouldProcess($feat, "Enable Windows Optional Feature")) {
                $res = Enable-WindowsOptionalFeature -Online -FeatureName $feat -NoRestart -ErrorAction Stop
                if ($res.RestartNeeded) { $needsReboot = $true }
                Write-CuprumInstallLog -Level "INFO" -Component "wsl" -Message "Enabled Windows feature '$feat' (RestartNeeded=$($res.RestartNeeded))."
            }
        }
        else {
            Write-CuprumInstallLog -Level "PASS" -Component "wsl" -Message "Windows optional feature '$feat' already enabled."
        }
    }
    if (-not $DryRun -and (Get-Command wsl.exe -ErrorAction SilentlyContinue)) {
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try { & wsl.exe --set-default-version 2 2>$null | Out-Null } finally { $ErrorActionPreference = $prevEap }
    }
    return [PSCustomObject]@{ RestartNeeded = $needsReboot }
}

function Test-CuprumLinuxDistro {
    param([Parameter(Mandatory = $true)][string]$DistroName)
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $raw = (& wsl.exe -d $DistroName -- cat /etc/os-release 2>$null)
        $rc = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = $prevPref
    }
    if ($rc -ne 0) { return [PSCustomObject]@{ Compatible = $false; DistroId = "unknown"; Family = "other"; VersionId = "unknown"; Detail = "os-release unreadable" } }
    $joined = ($raw -join "`n") -replace '"', ''
    $idVal = if ($joined -match '(?m)^ID=(\S+)') { $Matches[1].ToLower() } else { "unknown" }
    $idLike = if ($joined -match '(?m)^ID_LIKE=(.+)$') { $Matches[1].ToLower() } else { "" }
    $ver = if ($joined -match '(?m)^VERSION_ID=(\S+)') { $Matches[1] } else { "unknown" }
    if ($idVal -match 'android|chromeos') {
        return [PSCustomObject]@{ Compatible = $false; DistroId = $idVal; Family = "unsupported_embedded"; VersionId = $ver; Detail = "ID=$idVal (Tier 3 unsupported)" }
    }
    $supportedIds = @("debian","raspbian","ubuntu","linuxmint","pop","fedora","rhel","rocky","almalinux","centos","arch","manjaro","endeavouros","alpine","gentoo")
    $isCompat = ($supportedIds -contains $idVal) -or ($idVal -like "opensuse*") -or ($idLike -match 'debian|ubuntu|fedora|rhel|arch|suse')
    $fam = if ($idVal -in @("debian","raspbian","ubuntu","linuxmint","pop") -or $idLike -match 'debian|ubuntu') { "debian" }
           elseif ($idVal -eq "fedora") { "fedora" }
           elseif ($idVal -in @("rhel","rocky","almalinux","centos") -or $idLike -match 'fedora|rhel') { "rhel" }
           elseif ($idVal -in @("arch","manjaro","endeavouros") -or $idLike -match 'arch') { "arch" }
           elseif ($idVal -like "opensuse*" -or $idLike -match 'suse') { "suse" }
           elseif ($idVal -eq "alpine") { "alpine" }
           elseif ($idVal -eq "gentoo") { "gentoo" }
           else { "other" }
    return [PSCustomObject]@{
        Compatible = $isCompat
        DistroId   = $idVal
        Family     = $fam
        VersionId  = $ver
        Detail     = "ID=$idVal FAMILY=$fam VERSION_ID=$ver"
    }
}

function Test-CuprumDebian13Distro {
    param([Parameter(Mandatory = $true)][string]$DistroName)
    return Test-CuprumLinuxDistro -DistroName $DistroName
}

function Ensure-CuprumDebian13Wsl2 {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param(
        [string]$InstallRoot = "D:\Electronics",
        [string]$WslStorageRoot = "",
        [string]$PreferredDistroName = "Debian",
        [string]$DebianTarballPath = "",
        [switch]$AuthorizeDebianInstall,
        [switch]$DryRun
    )
    $distros = Get-CuprumRegisteredWslDistros
    $candidates = @($distros | Where-Object { $_.Version -eq 2 -and $_.Name -eq $PreferredDistroName }) +
                  @($distros | Where-Object { $_.Version -eq 2 -and $_.Name -ne $PreferredDistroName -and $_.Name -match "^(Debian|Ubuntu|Fedora|Rocky|AlmaLinux|Arch|openSUSE|Alpine)" })
    foreach ($cand in $candidates) {
        $probe = Test-CuprumLinuxDistro -DistroName $cand.Name
        if ($probe.Compatible) {
            Write-CuprumInstallLog -Level "PASS" -Component "wsl" -Message "Reusing existing compatible WSL2 Linux distribution '$($cand.Name)' ($($probe.Detail)) at '$($cand.BasePath)' (never overwriting)."
            return [PSCustomObject]@{
                DistroName = $cand.Name
                DistroId   = $probe.DistroId
                Family     = $probe.Family
                Reused     = $true
                BasePath   = $cand.BasePath
            }
        }
        Write-CuprumInstallLog -Level "WARN" -Component "wsl" -Message "Found WSL2 distro '$($cand.Name)' ($($probe.Detail)); not overwriting existing installation."
    }

    if (-not $AuthorizeDebianInstall) {
        throw "Compatible Debian 13 WSL2 distribution was not found. Re-run with -AuthorizeDebianInstall (and optional -DebianTarballPath <rootfs.tar.xz>) to provision Debian 13 cleanly without overwriting existing distros."
    }

    $targetStorage = if ($WslStorageRoot) { $WslStorageRoot } else { Join-Path $InstallRoot "wsl\debian13" }
    $targetName = if ($distros | Where-Object { $_.Name -eq $PreferredDistroName }) { "CuprumDebian13" } else { $PreferredDistroName }

    if ($DryRun) {
        Write-CuprumInstallLog -Level "INFO" -Component "wsl" -Message "DryRun: would provision WSL2 Debian distro '$targetName' into '$targetStorage'."
        return [PSCustomObject]@{ DistroName = $targetName; Reused = $false; BasePath = $targetStorage }
    }

    if ($DebianTarballPath) {
        if (-not (Test-Path $DebianTarballPath)) {
            throw "Supplied Debian rootfs archive '$DebianTarballPath' does not exist."
        }
        if ($DebianTarballPath -match "\.iso$") {
            throw "Cannot import an ISO directly into WSL2 ('$DebianTarballPath'). Supply a verified Debian 13 Minimal rootfs tarball (.tar, .tar.gz, .tar.xz, .wsl)."
        }
        if ($PSCmdlet.ShouldProcess($targetName, "Import Debian 13 rootfs into $targetStorage")) {
            New-Item -ItemType Directory -Force -Path $targetStorage | Out-Null
            & wsl.exe --import $targetName $targetStorage $DebianTarballPath --version 2
            if ($LASTEXITCODE -ne 0) { throw "wsl --import '$targetName' failed (exit=$LASTEXITCODE)." }
        }
    }
    else {
        if ($distros | Where-Object { $_.Name -eq $PreferredDistroName }) {
            throw "An existing WSL distribution named '$PreferredDistroName' is not compatible with Cuprum (Debian 13 Minimal). Cuprum refuses to overwrite it; supply -DebianTarballPath <debian13-rootfs.tar.xz> to import a separate '$targetName' instance safely."
        }
        if ($PSCmdlet.ShouldProcess($PreferredDistroName, "Install official Debian WSL distribution cleanly")) {
            & wsl.exe --install -d $PreferredDistroName --no-launch
            if ($LASTEXITCODE -ne 0) { throw "wsl --install -d $PreferredDistroName failed (exit=$LASTEXITCODE)." }
            $targetName = $PreferredDistroName
        }
    }

    Write-CuprumInstallLog -Level "PASS" -Component "wsl" -Message "Provisioned WSL2 Debian distribution '$targetName'."
    return [PSCustomObject]@{
        DistroName = $targetName
        Reused     = $false
        BasePath   = $targetStorage
    }
}

function Format-CuprumWslHostArg {
    param([string]$Value)
    if ($null -eq $Value -or $Value -eq "") { return '""' }
    if ($Value -notmatch '[\s"]') { return $Value }
    $escaped = $Value -replace '(\\*)"', '$1$1\"'
    $escaped = $escaped -replace '(\\+)$', '$1$1'
    return '"' + $escaped + '"'
}

function Invoke-CuprumWslBashScript {
    param(
        [Parameter(Mandatory = $true)][string]$DistroName,
        [Parameter(Mandatory = $true)][string]$ScriptText,
        [string[]]$Arguments = @(),
        [switch]$AsRoot
    )
    $b64Args = New-Object System.Collections.Generic.List[string]
    foreach ($a in $Arguments) {
        if ($null -eq $a -or $a -eq "") {
            $b64Args.Add("__CUPRUM_EMPTY__")
        }
        else {
            $b64Args.Add([Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($a)))
        }
    }

    $preambleLines = New-Object System.Collections.Generic.List[string]
    $setRefs = New-Object System.Collections.Generic.List[string]
    $unsetNames = New-Object System.Collections.Generic.List[string]
    for ($idx = 0; $idx -lt $b64Args.Count; $idx++) {
        $tok = $b64Args[$idx]
        $varName = "__ca$idx"
        if ($tok -eq "__CUPRUM_EMPTY__") {
            $preambleLines.Add("${varName}=''")
        }
        else {
            $preambleLines.Add(('__ca{0}="$(printf ''%s'' ''{1}'' | base64 -d)"' -f $idx, $tok))
        }
        $setRefs.Add('"$' + $varName + '"')
        $unsetNames.Add($varName)
    }
    if ($setRefs.Count -gt 0) {
        $preambleLines.Add("set -- " + ($setRefs -join " "))
        $preambleLines.Add("unset " + ($unsetNames -join " "))
    }
    else {
        $preambleLines.Add("set --")
    }
    $fullScript = (($preambleLines -join "`n") + "`n" + ($ScriptText -replace "`r`n", "`n"))

    $tmpWin = [System.IO.Path]::Combine([System.IO.Path]::GetTempPath(), "cuprum-wsl-" + [Guid]::NewGuid().ToString("N") + ".sh")
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($tmpWin, $fullScript + "`n", $utf8NoBom)
    try {
        $tmpWsl = ConvertTo-CuprumWslPath -WinPath $tmpWin
        $argTokens = New-Object System.Collections.Generic.List[string]
        $argTokens.Add("-d")
        $argTokens.Add((Format-CuprumWslHostArg $DistroName))
        if ($AsRoot) {
            $argTokens.Add("-u")
            $argTokens.Add("root")
        }
        $argTokens.Add("--")
        $argTokens.Add("bash")
        $argTokens.Add((Format-CuprumWslHostArg $tmpWsl))

        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = "wsl.exe"
        $psi.Arguments = ($argTokens -join " ")
        $psi.UseShellExecute = $false
        $psi.RedirectStandardInput = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
        $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
        $psi.CreateNoWindow = $true

        $proc = [System.Diagnostics.Process]::new()
        $proc.StartInfo = $psi
        $null = $proc.Start()
        try {
            $errTask = $proc.StandardError.ReadToEndAsync()
            $stdout = $proc.StandardOutput.ReadToEnd()
            $stderr = $errTask.GetAwaiter().GetResult()
            $proc.WaitForExit()
            $rc = [int]$proc.ExitCode
        }
        finally {
            $proc.Dispose()
        }
    }
    finally {
        if (Test-Path $tmpWin) { Remove-Item -Force -Path $tmpWin -ErrorAction SilentlyContinue }
    }

    $combined = @($stdout, $stderr) | Where-Object { $_ -and $_.Trim().Length -gt 0 }
    return [PSCustomObject]@{
        ExitCode = $rc
        Output   = ($combined -join "`n").TrimEnd()
    }
}

function Set-CuprumWslSystemdAndSubuid {
    param(
        [Parameter(Mandatory = $true)][string]$DistroName,
        [switch]$DryRun
    )
    if ($DryRun) {
        Write-CuprumInstallLog -Level "INFO" -Component "wsl" -Message "DryRun: would ensure systemd=true in /etc/wsl.conf and subuid/subgid for non-root user."
        return
    }
    $whoamiRes = & wsl.exe -d $DistroName -- id -un 2>$null
    $user = if ($LASTEXITCODE -eq 0 -and $whoamiRes) { "$whoamiRes".Trim() } else { "root" }

    $script = @'
set -euo pipefail
TARGET_USER="${1:?missing target user}"
mkdir -p /etc
touch /etc/wsl.conf
WSL_CONF_CHANGED=0
if command -v systemctl >/dev/null 2>&1 || [ -d /run/systemd/system ]; then
  if ! grep -qE '^\s*systemd\s*=\s*true' /etc/wsl.conf; then
    WSL_CONF_CHANGED=1
    if grep -qE '^\[boot\]' /etc/wsl.conf; then
      sed -i '/^\[boot\]/a systemd=true' /etc/wsl.conf
    else
      printf '\n[boot]\nsystemd=true\n' >> /etc/wsl.conf
    fi
  fi
fi
if [ "$TARGET_USER" = "root" ]; then
  DEFAULT_NONROOT="$(awk -F: '$3>=1000 && $3<65000 {print $1; exit}' /etc/passwd || true)"
  if [ -z "$DEFAULT_NONROOT" ]; then
    DEFAULT_NONROOT="cuprum"
    if command -v useradd >/dev/null 2>&1; then
      useradd -m -s /bin/bash "$DEFAULT_NONROOT"
    elif command -v adduser >/dev/null 2>&1; then
      adduser -D "$DEFAULT_NONROOT" 2>/dev/null || adduser --disabled-password --gecos "" "$DEFAULT_NONROOT"
    fi
    echo "CREATED_NONROOT_USER:${DEFAULT_NONROOT}"
  fi
  TARGET_USER="$DEFAULT_NONROOT"
  if ! grep -qE '^\s*default\s*=' /etc/wsl.conf; then
    WSL_CONF_CHANGED=1
    if grep -qE '^\[user\]' /etc/wsl.conf; then
      sed -i "/^\[user\]/a default=${TARGET_USER}" /etc/wsl.conf
    else
      printf '\n[user]\ndefault=%s\n' "$TARGET_USER" >> /etc/wsl.conf
    fi
  fi
fi
if [ "$TARGET_USER" != "root" ]; then
  if ! grep -q "^${TARGET_USER}:" /etc/subuid 2>/dev/null; then
    echo "${TARGET_USER}:100000:65536" >> /etc/subuid
  fi
  if ! grep -q "^${TARGET_USER}:" /etc/subgid 2>/dev/null; then
    echo "${TARGET_USER}:100000:65536" >> /etc/subgid
  fi
  if [ "$(ps -p 1 -o comm= 2>/dev/null || true)" = "systemd" ]; then
    loginctl enable-linger "$TARGET_USER" 2>/dev/null || true
  fi
fi
if [ "$WSL_CONF_CHANGED" -eq 1 ]; then
  echo "NEEDS_WSL_TERMINATE=1"
fi
'@
    $res = Invoke-CuprumWslBashScript -DistroName $DistroName -ScriptText $script -Arguments @($user) -AsRoot
    if ($res.ExitCode -ne 0) {
        throw "Failed configuring /etc/wsl.conf systemd & subuid in '$DistroName': $($res.Output)"
    }
    if ($res.Output -match 'NEEDS_WSL_TERMINATE=1') {
        Write-CuprumInstallLog -Level "INFO" -Component "wsl" -Message "Restarting WSL distro '$DistroName' to activate systemd and non-root default user..."
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try {
            & wsl.exe --terminate $DistroName 2>$null | Out-Null
            $null = & wsl.exe -d $DistroName -- true 2>$null
        }
        finally {
            $ErrorActionPreference = $prevEap
        }
    }
    Write-CuprumInstallLog -Level "PASS" -Component "wsl" -Message "Configured WSL2 systemd=true and subuid/subgid for user '$user' in '$DistroName'."
}
