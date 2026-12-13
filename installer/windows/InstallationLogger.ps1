<#
.SYNOPSIS
    Structured logging helper for Cuprum Windows Administrator installation & package resolution.
#>

$script:CuprumLogFile = $null

function Get-CuprumRedactedText {
    param([string]$Text)
    if ([string]::IsNullOrEmpty($Text)) { return $Text }
    $redacted = $Text `
        -replace '(?i)(access_token|refresh_token|client_secret|authorization_code|id_token|code_verifier|token)\s*[:=]\s*[^\s,;"]+', '$1=[REDACTED]' `
        -replace 'ya29\.[A-Za-z0-9._-]+', '[REDACTED_OAUTH_TOKEN]' `
        -replace '1//[A-Za-z0-9._-]+', '[REDACTED_REFRESH_TOKEN]' `
        -replace 'GOCSPX-[A-Za-z0-9._-]+', '[REDACTED_CLIENT_SECRET]'
    return $redacted
}

function Initialize-CuprumInstallLog {
    param(
        [Parameter(Mandatory = $false)]
        [string]$LogDirectory = ""
    )
    $stamp = (Get-Date -Format "yyyyMMdd-HHmmss")
    $targetDir = if ($LogDirectory) {
        $LogDirectory
    }
    elseif ($env:LOCALAPPDATA) {
        Join-Path $env:LOCALAPPDATA "Cuprum\logs"
    }
    else {
        [System.IO.Path]::GetTempPath()
    }
    New-Item -ItemType Directory -Force -Path $targetDir | Out-Null
    $script:CuprumLogFile = Join-Path $targetDir "cuprum-install-$stamp.log"
    Write-CuprumInstallLog -Level "INFO" -Component "installer" -Message "Initialized installation log at '$($script:CuprumLogFile)'."
    return $script:CuprumLogFile
}

function Get-CuprumInstallLogPath {
    return $script:CuprumLogFile
}

function Write-CuprumInstallLog {
    param(
        [ValidateSet("INFO", "WARN", "WARNING", "ERROR", "PASS", "FAIL", "UNVERIFIED", "NOT CONFIGURED")]
        [string]$Level = "INFO",
        [string]$Component = "installer",
        [Parameter(Mandatory = $true)]
        [string]$Message
    )
    $safeMsg = Get-CuprumRedactedText -Text $Message
    $ts = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    $entry = [ordered]@{
        timestamp = $ts
        level     = $Level
        component = $Component
        message   = $safeMsg
    }
    $line = ($entry | ConvertTo-Json -Compress)
    if ($script:CuprumLogFile) {
        Add-Content -Path $script:CuprumLogFile -Value $line -Encoding UTF8
    }
    switch ($Level) {
        "ERROR"      { Write-Host "[$ts] [$Level] [$Component] $safeMsg" -ForegroundColor Red }
        "FAIL"       { Write-Host "[$ts] [$Level] [$Component] $safeMsg" -ForegroundColor Red }
        "WARN"       { Write-Host "[$ts] [$Level] [$Component] $safeMsg" -ForegroundColor Yellow }
        "WARNING"    { Write-Host "[$ts] [$Level] [$Component] $safeMsg" -ForegroundColor Yellow }
        "UNVERIFIED" { Write-Host "[$ts] [$Level] [$Component] $safeMsg" -ForegroundColor Yellow }
        "PASS"       { Write-Host "[$ts] [$Level] [$Component] $safeMsg" -ForegroundColor Green }
        default      { Write-Host "[$ts] [$Level] [$Component] $safeMsg" }
    }
}

function Write-CuprumPackageLog {
    param(
        [Parameter(Mandatory = $true)][string]$PackageName,
        [string]$Version = "unknown",
        [string]$Source = "unknown",
        [ValidateSet("INSTALLED", "ALREADY_PRESENT", "SKIPPED", "FAILED", "CONFLICT")]
        [string]$Status = "INSTALLED",
        [string]$Details = ""
    )
    $msg = "package=$PackageName version=$Version source=$Source status=$Status"
    if ($Details) { $msg = "$msg details=$Details" }
    $lvl = if ($Status -in @("FAILED", "CONFLICT")) { "ERROR" } else { "INFO" }
    Write-CuprumInstallLog -Level $lvl -Component "package-installer" -Message $msg
}
