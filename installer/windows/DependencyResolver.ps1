<#
.SYNOPSIS
    Resolves common runtime dependencies and pod-specific dependency closures from centralized manifests
    without requiring Python or YAML libraries on the Windows host.
#>

function Assert-CuprumPythonLockValid {
    param([Parameter(Mandatory = $true)][string]$PythonLockPath)

    if (-not (Test-Path $PythonLockPath)) {
        throw "Missing locked Python requirements '$PythonLockPath'."
    }
    $lineNo = 0
    foreach ($raw in (Get-Content -Path $PythonLockPath)) {
        $lineNo++
        $trimmed = $raw.Trim()
        if (-not $trimmed -or $trimmed.StartsWith("#")) {
            continue
        }
        if ($trimmed -notmatch '^[A-Za-z0-9_.-]+==[A-Za-z0-9.+_-]+(\s+#.*)?$') {
            throw "SECURITY/INTEGRITY ERROR: Malformed pinned requirement at ${PythonLockPath}:${lineNo}: '$trimmed'."
        }
    }
}

function Resolve-CuprumCommonDependencies {
    param([Parameter(Mandatory = $true)][string]$RepoRoot)

    $commonYaml = Join-Path $RepoRoot "dependencies\common-packages.yaml"
    $pyLock = Join-Path $RepoRoot "dependencies\python-requirements.lock"
    $conflictsYaml = Join-Path $RepoRoot "dependencies\dependency-conflicts.yaml"

    if (-not (Test-Path $commonYaml)) { throw "Missing centralized common manifest '$commonYaml'." }
    Assert-CuprumPythonLockValid -PythonLockPath $pyLock

    # Extract Debian 13 APT common foundation entries from dependencies/common-packages.yaml
    $aptPkgs = @()
    $inAptSection = $false
    foreach ($line in (Get-Content -Path $commonYaml)) {
        if ($line -match '^common_debian_apt_packages:\s*$') {
            $inAptSection = $true
            continue
        }
        if ($inAptSection) {
            if ($line -match '^[a-zA-Z0-9_]+:\s*') {
                $inAptSection = $false
                continue
            }
            if ($line -match '^\s*-\s*package:\s*(\S+)') {
                $aptPkgs += $Matches[1].Trim()
            }
        }
    }

    # Extract [COMMON_RUNTIME_VENV] locked requirements from dependencies/python-requirements.lock
    $commonPyReqs = @()
    $inCommonPy = $false
    foreach ($raw in (Get-Content -Path $pyLock)) {
        $trimmed = $raw.Trim()
        if ($trimmed -match '^#\s*\[COMMON_RUNTIME_VENV:') {
            $inCommonPy = $true
            continue
        }
        if ($inCommonPy -and $trimmed -match '^#\s*\[POD_ISOLATED_ENVS\]') {
            $inCommonPy = $false
            continue
        }
        if ($inCommonPy -and $trimmed -and -not $trimmed.StartsWith("#")) {
            $spec = ($trimmed -split '#')[0].Trim()
            if ($spec) { $commonPyReqs += $spec }
        }
    }

    return [PSCustomObject]@{
        CommonYamlPath  = $commonYaml
        PythonLockPath  = $pyLock
        ConflictsPath   = $conflictsYaml
        AptPackages     = $aptPkgs
        PythonLockSpecs = $commonPyReqs
        VenvPath        = "/opt/cuprum/venv"
    }
}

function Find-CuprumRustBinary {
    param([Parameter(Mandatory = $true)][string]$RepoRoot)
    foreach ($candidate in @(
        (Join-Path $RepoRoot "core\rust\target\release\cuprum.exe"),
        (Join-Path $RepoRoot "core\rust\target\debug\cuprum.exe")
    )) {
        if (Test-Path $candidate) { return $candidate }
    }
    $cmd = Get-Command "cuprum.exe" -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    return $null
}

function Resolve-CuprumPodDependencies {
    param(
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [Parameter(Mandatory = $true)][string]$PodOrCategory,
        [string[]]$RequestedTools = @()
    )

    $matrixPath = Join-Path $RepoRoot "reports\dependency-audit\tool-dependency-matrix.json"
    $pyLock = Join-Path $RepoRoot "dependencies\python-requirements.lock"
    $regPath = Join-Path $RepoRoot "registry\data\electronics-tools.json"

    if (-not (Test-Path $matrixPath)) { throw "Missing audit matrix '$matrixPath'." }
    if (-not (Test-Path $regPath)) { throw "Missing registry '$regPath'." }
    Assert-CuprumPythonLockValid -PythonLockPath $pyLock

    $podNorm = $PodOrCategory.Trim().ToLower()
    if (-not $podNorm.StartsWith("cuprum-") -and $podNorm -ne "custom") {
        $podNorm = "cuprum-$podNorm"
    }

    $folderMap = @{
        "cuprum-tcad"            = "tcad"
        "cuprum-icdesign"        = "icdesign"
        "cuprum-fpga"            = "fpga"
        "cuprum-pcb"             = "pcb"
        "cuprum-embedded"        = "embedded"
        "cuprum-toolchain"       = "programming_build"
        "cuprum-instrumentation" = "instrumentation"
        "cuprum-rf-dsp"          = "rf-dsp"
        "cuprum-aiml"            = "aiml"
        "cuprum-infra"           = "infrastructure_devops"
        "cuprum-docs"            = "documentation"
    }

    # Prefer authoritative Rust resolver (`cuprum resolve-pod --offline`) whenever compiled binary is present
    $rustBin = Find-CuprumRustBinary -RepoRoot $RepoRoot
    if ($rustBin) {
        $cliArgs = @("resolve-pod", $podNorm, "--repo-root", $RepoRoot, "--offline")
        if ($RequestedTools.Count -gt 0) {
            $cliArgs += @("--tools", ($RequestedTools -join ","))
        }
        $rawRust = & $rustBin @cliArgs 2>&1 | Out-String
        if ($LASTEXITCODE -ne 0) {
            throw "Authoritative Rust dependency resolution failed: $rawRust"
        }
        $resp = $rawRust | ConvertFrom-Json
        if ($resp.PSObject.Properties.Name -contains 'ok' -and -not $resp.ok) {
            throw "Authoritative Rust dependency resolution rejected: $($resp.error.message)"
        }
        $plan = if ($resp.PSObject.Properties.Name -contains 'data' -and $resp.data) { $resp.data } else { $resp }
        $podFolder = $folderMap[$plan.target_pod]
        $pyOut = if ($plan.pinned_python_packages) { @($plan.pinned_python_packages) } else { @($plan.pod_python_packages) }
        return [PSCustomObject]@{
            PodImage              = $plan.target_pod
            PodFolder             = $podFolder
            SeedTools             = @($plan.ordered_tool_ids)
            TransitiveToolClosure = @($plan.ordered_tool_ids)
            AptPackages           = @($plan.pod_apt_packages | Sort-Object)
            PythonLockSpecs       = @($pyOut | Sort-Object)
            BlockedRestricted     = @($plan.skipped_license_restricted)
            SourceBuildTools      = @($plan.missing_apt_or_source_built)
            Warnings              = @($plan.warnings)
            ConflictIds           = @($plan.conflicts | ForEach-Object { $_.id })
            PodVenvPath           = "/opt/cuprum/pods/$($plan.target_pod)/venv"
            ResolvedVia           = "rust-resolver-engine"
        }
    }

    $matrix = (Get-Content -Raw -Path $matrixPath | ConvertFrom-Json).tools
    $reg = (Get-Content -Raw -Path $regPath | ConvertFrom-Json)

    $toolById = @{}
    foreach ($row in $matrix) {
        $toolById[$row.tool_id] = $row
    }
    $regToolById = @{}
    foreach ($cat in $reg.categories) {
        foreach ($t in $cat.tools) {
            $regToolById[$t.tool_id] = $t
        }
    }

    $podSeeds = @()
    if ($RequestedTools.Count -gt 0) {
        $podSeeds = $RequestedTools
    }
    else {
        foreach ($row in $matrix) {
            if ($row.pod_image -eq $podNorm -or $row.category_id -eq $PodOrCategory.Trim().ToLower()) {
                $podSeeds += $row.tool_id
            }
        }
    }
    if ($podSeeds.Count -eq 0) {
        throw "No registered tools matched pod or category '$PodOrCategory'."
    }

    # Transitive closure DFS over tool_id dependencies
    $visited = [System.Collections.Generic.HashSet[string]]::new()
    $ordered = [System.Collections.Generic.List[string]]::new()
    $visit = {
        param([string]$tid)
        if ($visited.Contains($tid)) { return }
        $visited.Add($tid) | Out-Null
        if ($regToolById.ContainsKey($tid)) {
            foreach ($dep in $regToolById[$tid].dependencies) {
                & $visit $dep
            }
        }
        $ordered.Add($tid)
    }
    foreach ($seed in $podSeeds) {
        & $visit $seed
    }

    $podApt = [System.Collections.Generic.HashSet[string]]::new()
    $podPy = [System.Collections.Generic.HashSet[string]]::new()
    $blocked = @()
    $sourceOnly = @()
    $warnings = @()

    foreach ($tid in $ordered) {
        $meta = $toolById[$tid]
        if (-not $meta) { continue }
        if ($meta.verification_status -eq "LICENSE RESTRICTED") {
            $blocked += "$tid ($($meta.licensing_restrictions))"
            continue
        }
        if ($meta.verification_status -eq "PARTIALLY VERIFIED") {
            $warnings += "$tid ($($meta.verification_evidence))"
        }
        if ($meta.system_packages -and $meta.system_packages -notmatch '^none') {
            foreach ($p in ($meta.system_packages -split ',')) {
                $clean = $p.Trim()
                if ($clean -and $clean -notin @("elmerfem-csc", "magic", "openems")) {
                    $podApt.Add($clean) | Out-Null
                }
            }
        }
        if ($meta.container_requirements -match 'source_container') {
            $sourceOnly += $tid
        }
    }

    # Pull exact pinned Python requirements for the pod folder from python-requirements.lock
    $targetFolders = [System.Collections.Generic.HashSet[string]]::new()
    $podFolder = $folderMap[$podNorm]
    if ($podFolder) {
        $targetFolders.Add($podFolder) | Out-Null
    }
    elseif ($RequestedTools.Count -gt 0) {
        foreach ($tid in $ordered) {
            if ($toolById.ContainsKey($tid)) {
                $pf = $folderMap[$toolById[$tid].pod_image]
                if ($pf) { $targetFolders.Add($pf) | Out-Null }
            }
        }
    }
    $requestedPyNames = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    if ($RequestedTools.Count -gt 0) {
        foreach ($tid in $ordered) {
            $meta = $toolById[$tid]
            if ($meta -and $meta.python_and_other_dependencies -and $meta.python_and_other_dependencies -ne "none") {
                foreach ($depTok in ($meta.python_and_other_dependencies -split ',')) {
                    $cleanDep = (($depTok -split ';')[0] -split '[<>=!~\s]')[0].Trim()
                    if ($cleanDep) { $requestedPyNames.Add($cleanDep) | Out-Null }
                }
            }
        }
    }

    $currentFolder = ""
    foreach ($raw in (Get-Content -Path $pyLock)) {
        $tline = $raw.Trim()
        if ($tline -match '^#\s*---\s*pod folder:\s*([^\s]+)\s*---$') {
            $currentFolder = $Matches[1]
            continue
        }
        if ($currentFolder -and $targetFolders.Contains($currentFolder) -and $tline -and -not $tline.StartsWith("#")) {
            $spec = ($tline -split '#')[0].Trim()
            if ($spec) {
                $pkgName = ($spec -split '==')[0].Trim()
                if ($RequestedTools.Count -eq 0 -or $requestedPyNames.Contains($pkgName)) {
                    $podPy.Add($spec) | Out-Null
                }
            }
        }
    }

    return [PSCustomObject]@{
        PodImage              = $podNorm
        PodFolder             = $podFolder
        SeedTools             = $podSeeds
        TransitiveToolClosure = @($ordered)
        AptPackages           = @($podApt | Sort-Object)
        PythonLockSpecs       = @($podPy | Sort-Object)
        BlockedRestricted     = $blocked
        SourceBuildTools      = $sourceOnly
        Warnings              = $warnings
        PodVenvPath           = "/opt/cuprum/pods/$podNorm/venv"
    }
}
