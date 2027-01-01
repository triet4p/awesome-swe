[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Binary,
    [Parameter(Mandatory = $true)][string]$Scratch,
    [Parameter(Mandatory = $true)][string]$RunnerSpec,
    [switch]$VerificationState
)

$ErrorActionPreference = 'Stop'
$launcherDir = $PSScriptRoot
. (Join-Path $launcherDir 'replay-lib.ps1')
. (Join-Path $launcherDir 'replay-compare.ps1')

function Resolve-InputPath {
    param([Parameter(Mandatory = $true)][string]$Path, [string]$Label)
    $resolved = [System.IO.Path]::GetFullPath($Path)
    if (-not (Test-Path -LiteralPath $resolved)) { throw "$Label not found: $resolved" }
    return $resolved
}

$binaryPath = Resolve-InputPath -Path $Binary -Label 'Binary'
$scratchPath = [System.IO.Path]::GetFullPath($Scratch)
$runnerSpecPath = Resolve-InputPath -Path $RunnerSpec -Label 'RunnerSpec'
if ($scratchPath.StartsWith($launcherDir + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'Scratch must be outside the launcher directory (ZIP or source tree must stay read-only).'
}
if (-not (Test-Path -LiteralPath $binaryPath -PathType Leaf)) { throw "Binary is not a file: $binaryPath" }
if (-not (Test-Path -LiteralPath $runnerSpecPath -PathType Leaf)) { throw "RunnerSpec is not a file: $runnerSpecPath" }

$matrix = Get-Content -LiteralPath (Join-Path $launcherDir 'matrix.json') -Raw | ConvertFrom-Json
$profile = Get-Content -LiteralPath $runnerSpecPath -Raw | ConvertFrom-Json
$activeCases = @($matrix.cases)
$stateRootBase = $null
if ($VerificationState) {
    . (Join-Path $launcherDir 'replay-verification.ps1')
    $stateRootBase = Join-Path $scratchPath 'verification-state'
    if (-not $stateRootBase.StartsWith($scratchPath + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw 'Verification state root must be under the caller scratch root.'
    }
    $activeCases += @($matrix.verification_cases)
}
if ($profile.schema -ne 'aw-swe-planner-replay-runner/1') {
    throw 'RunnerSpec schema must be aw-swe-planner-replay-runner/1.'
}

function Resolve-ProfileTool {
    param([string]$Name)
    $entry = $profile.tools.$Name
    if ($null -eq $entry) { throw "RunnerSpec missing tools.$Name" }
    $exe = [System.IO.Path]::GetFullPath([string]$entry.executable)
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "RunnerSpec tools.$Name executable missing: $exe" }
    $digest = if ($entry.digest) {
        $expected = ([string]$entry.digest).ToLowerInvariant()
        $actual = Get-Sha256Hex -Path $exe
        if ($actual -ne $expected) { throw "RunnerSpec tools.$Name digest mismatch" }
        $actual
    } else {
        Get-Sha256Hex -Path $exe
    }
    return [pscustomobject]@{
        plain = $exe
        canonical = ConvertTo-CanonicalPath -Path $exe
        version = [string]$entry.version
        digest = $digest
    }
}

$ruff = Resolve-ProfileTool -Name 'ruff'
$pyright = Resolve-ProfileTool -Name 'pyright'
$powershell = Resolve-ProfileTool -Name 'powershell'
$toolPaths = @{
    ruff = (Get-PlainPath $ruff.canonical)
    ruff_canonical = $ruff.canonical
    ruff_version = $ruff.version
    ruff_digest = $ruff.digest
    pyright = (Get-PlainPath $pyright.canonical)
    pyright_version = $pyright.version
    powershell = $powershell.plain
    powershell_canonical = $powershell.canonical
    powershell_digest = $powershell.digest
    gate_probe = ''
}

New-Item -ItemType Directory -Path $scratchPath -Force | Out-Null
$caseRoot = Join-Path $scratchPath 'cases'
$grantRoot = Join-Path $scratchPath 'grants'
$contractRoot = Join-Path $scratchPath 'contracts'
$canaryBin = Join-Path $scratchPath 'canary-bin'
$referenceRoot = Join-Path $scratchPath 'reference'
$outputRoot = Join-Path $scratchPath 'outputs'
foreach ($dir in @($caseRoot, $grantRoot, $contractRoot, $canaryBin, $referenceRoot, $outputRoot)) {
    if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
}
if ($VerificationState) {
    foreach ($dir in @($stateRootBase, (Join-Path $scratchPath 'verification-barriers'), (Join-Path $scratchPath 'verification-tools'))) {
        if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
    }
}
$canaryMarker = Join-Path $scratchPath 'canary-marker.txt'
foreach ($name in $script:CANARY_BINARIES) {
    Write-Utf8NoBom -Path (Join-Path $canaryBin $name) -Text (
        '@echo off' + "`r`n" + 'echo ' + $script:CANARY_TOKEN + ' >> "' + $canaryMarker + '"' + "`r`n"
    )
}

$baseDir = Join-Path $launcherDir 'base'
$ledgerCases = New-Object 'System.Collections.Generic.List[object]'
$setupError = $null

foreach ($case in $activeCases) {
    $caseId = [string]$case.id
    $isVerificationCase = ($VerificationState -and $case.PSObject.Properties.Name -contains 'steps')
    Write-Output "CASE=$caseId"
    $caseDir = Join-Path $caseRoot $caseId
    $repo = Join-Path $caseDir 'repo'
    $grantDir = Join-Path $grantRoot $caseId
    $refDir = Join-Path $referenceRoot $caseId
    New-Item -ItemType Directory -Path $grantDir -Force | Out-Null
    $caseToolsDir = Join-Path $caseDir 'tools'
    New-Item -ItemType Directory -Path $caseToolsDir -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $launcherDir 'tools/gate-probe.ps1') -Destination (Join-Path $caseToolsDir 'gate-probe.ps1')
    Copy-Item -LiteralPath (Join-Path $launcherDir 'tools/sentinel-child.ps1') -Destination (Join-Path $caseToolsDir 'sentinel-child.ps1')
    $caseToolPaths = @{}
    foreach ($entry in $toolPaths.GetEnumerator()) { $caseToolPaths[$entry.Key] = $entry.Value }
    $caseToolPaths.gate_probe = (ConvertTo-CanonicalPath -Path (Join-Path $caseToolsDir 'gate-probe.ps1'))
    if (Test-Path -LiteralPath $canaryMarker) { Remove-Item -LiteralPath $canaryMarker -Force }

    $allOutput = ''
    $planExit = -1
    $executeExit = -1
    $caseRecord = $null
    try {
        if ($isVerificationCase) {
            $caseRecord = Invoke-VerificationCase -Case $case -Matrix $matrix -Binary $binaryPath -LauncherDir $launcherDir `
                -CaseRoot $caseRoot -GrantRoot $grantRoot -ContractRoot $contractRoot -ReferenceRoot $referenceRoot `
                -OutputRoot $outputRoot -StateRootBase $stateRootBase -CanaryBin $canaryBin `
                -CanaryMarker $canaryMarker -ToolPaths $toolPaths
            $ledgerCases.Add($caseRecord)
            Write-Output ("RESULT={0} VERDICT={1} MISMATCHES={2}" -f $caseId, $caseRecord.verdict, @($caseRecord.mismatches).Count)
            continue
        }
        $fixture = New-CaseRepository -Case $case -Matrix $matrix -BaseDir $baseDir -Repo $repo -Bin $binaryPath -ToolsDir $caseToolsDir -ToolPaths $caseToolPaths
        $baseOid = $fixture.base
        $headOid = $fixture.head
        $envMap = New-FanoutEnv -CanaryBin $canaryBin
        $boundArgs = @('plan', '--root', $repo, '--base', $baseOid, '--head', $headOid, '--boundary', ([string]$case.boundary), '--json')

        $planCall = Invoke-Captured -Executable $binaryPath -Arguments $boundArgs -WorkingDirectory $repo -Environment $envMap
        $planExit = $planCall.exit
        $allOutput += $planCall.stdout + "`n" + $planCall.stderr + "`n"
        if (-not $planCall.stdout.Trim()) {
            throw "plan emitted no JSON for $caseId`: $($planCall.stderr.Trim())"
        }
        $planData = ConvertFrom-PlanReport -JsonText $planCall.stdout

        $actual = $null
        if ([bool]$case.execute) {
            $grantPath = Join-Path $grantDir 'runner-spec.json'
            $grant = New-CallerGrant -Case $case -Matrix $matrix -BaseOid $baseOid -HeadOid $headOid -GrantPath $grantPath -GrantScratch $grantDir -ToolsDir $caseToolsDir -ToolPaths $caseToolPaths
            $executeArgs = $boundArgs + @('--execute', '--runner-spec', $grant.path)
            $executeCall = Invoke-Captured -Executable $binaryPath -Arguments $executeArgs -WorkingDirectory $repo -Environment $envMap
            $executeExit = $executeCall.exit
            $allOutput += $executeCall.stdout + "`n" + $executeCall.stderr + "`n"
            if (-not $executeCall.stdout.Trim()) {
                throw "plan --execute emitted no JSON for $caseId`: $($executeCall.stderr.Trim())"
            }
            $planData = ConvertFrom-PlanReport -JsonText $executeCall.stdout
            $actual = $planData.actual
        }

        $before = Get-PolicySnapshot -Repo $repo -ContractDir $contractRoot -ReferenceDir $refDir
        $reference = Invoke-ColdReference -Case $case -Matrix $matrix -Repo $repo -BaseOid $baseOid -HeadOid $headOid -ReferenceDir $refDir -ToolsDir $caseToolsDir -CanaryBin $canaryBin -ToolPaths $caseToolPaths
        $after = Get-PolicySnapshot -Repo $repo -ContractDir $contractRoot -ReferenceDir $refDir

        $policyBefore = @{}
        $policyAfter = @{}
        foreach ($name in $before.Keys) { if (-not $name.StartsWith('reference/')) { $policyBefore[$name] = $before[$name] } }
        foreach ($name in $after.Keys) { if (-not $name.StartsWith('reference/')) { $policyAfter[$name] = $after[$name] } }
        $expectedRefFiles = @('reference/raw-pyright.json', 'reference/raw-ruff.json', 'reference/offered.json')
        if ($Case.gate -eq 'permitted') { $expectedRefFiles += 'reference/raw-gate.json' }
        $refFiles = @($after.Keys | Where-Object { $_.StartsWith('reference/') } | Sort-Object)
        $referenceIntact = ((@($expectedRefFiles | Sort-Object) -join '|') -ceq ($refFiles -join '|'))
        if ($referenceIntact) {
            $rawPyright = Get-Content -LiteralPath (Join-Path $refDir 'raw-pyright.json') -Raw | ConvertFrom-Json
            $rawPyrightRows = @(New-DiagnosticRows -Repo $repo -Diagnostics $rawPyright.generalDiagnostics -RuleKey 'rule' | Sort-Object)
            $referenceIntact = ((ConvertTo-Json -InputObject $rawPyrightRows -Compress) -ceq (ConvertTo-Json -InputObject @($reference.pyright.diagnostics | Sort-Object) -Compress))
        }

        $spawnMarkers = if (Test-Path -LiteralPath $canaryMarker) { @(Get-Content -LiteralPath $canaryMarker).Count } else { 0 }
        $sentinelFile = Join-Path $caseToolsDir 'sentinel-ran.txt'
        $sentinelCount = if (Test-Path -LiteralPath $sentinelFile) { @(Get-Content -LiteralPath $sentinelFile).Count } else { 0 }
        $sentinelChildFile = Join-Path $caseToolsDir 'sentinel-child-ran.txt'
        $sentinelChildCount = if (Test-Path -LiteralPath $sentinelChildFile) { @(Get-Content -LiteralPath $sentinelChildFile).Count } else { 0 }
        $stdoutLeaks = @(($allOutput -split "`n") | Where-Object { $_ -like "*$($matrix.canary_token)*" }).Count
        $gitMatches = ($planData.candidate.base_oid -ceq $baseOid) -and ($planData.candidate.head_oid -ceq $headOid) -and ($planData.candidate.view -ceq 'base_head')

        $invariants = @{
            spawn_markers = $spawnMarkers
            sentinel = $sentinelCount
            sentinel_child = $sentinelChildCount
            stdout_leaks = $stdoutLeaks
            policy_unchanged = (Test-SnapshotEqual -Before $policyBefore -After $policyAfter)
            reference_unchanged = [bool]$referenceIntact
            git_view_matches = $gitMatches
        }

        $comparison = Compare-CaseExpectation -Case $case -Plan $planData -Reference $reference -BaseOid $baseOid -HeadOid $headOid -Invariants $invariants
        $caseRecord = [ordered]@{
            case_id = $caseId
            family = [string]$case.family
            dimension = [string]$case.dimension
            boundary = [string]$case.boundary
            base_oid = $baseOid
            head_oid = $headOid
            fixture_diff = $fixture.diff
            plan_exit = $planExit
            execute_exit = $executeExit
            plan = $planData
            reference = $reference
            invariants = $invariants
            verdict = $comparison.verdict
            rows = $comparison.rows
            mismatches = $comparison.mismatches
            explained_invocation_deltas = $comparison.explained_invocation_deltas
            intentional_gap = $comparison.intentional_gap
            expected_red = ([int]$reference.pyright.error_count -gt 0)
        }
    } catch {
        $setupError = "$caseId [setup_error]: $($_.Exception.Message)"
        $caseRecord = [ordered]@{
            case_id = $caseId
            family = [string]$case.family
            dimension = [string]$case.dimension
            verification = [bool]$isVerificationCase
            verdict = 'setup_error'
            setup_error = $true
            rows = @()
            steps = @()
            reference = [ordered]@{ pyright = [ordered]@{ error_count = 0 }; ruff = [ordered]@{ error_count = 0 }; offered = 0; type_root_files = @() }
            mismatches = @([pscustomobject]@{ row_id = 'harness/setup_error'; expected = 'complete fixture, plan, reference'; observed = $setupError; match = $false; note = $_.ScriptStackTrace })
            explained_invocation_deltas = @()
            intentional_gap = $false
            expected_red = $false
        }
    }
    Write-Utf8NoBom -Path (Join-Path $outputRoot "$caseId.json") -Text ($caseRecord | ConvertTo-Json -Depth 16)
    $ledgerCases.Add($caseRecord)
    Write-Output ("RESULT={0} VERDICT={1} MISMATCHES={2}" -f $caseId, $caseRecord.verdict, @($caseRecord.mismatches).Count)
}

$failures = @($ledgerCases | Where-Object { $_.verdict -ne 'pass' })
$setupErrors = @($ledgerCases | Where-Object { $_.verdict -eq 'setup_error' })
$totalMismatches = 0
foreach ($record in $ledgerCases) { $totalMismatches += @($record.mismatches).Count }
$ledger = [ordered]@{
    schema = 'aw-swe-planner-replay-ledger/1'
    verification_state = [bool]$VerificationState
    state_root = $stateRootBase
    binary = $binaryPath
    runner_spec = $runnerSpecPath
    scratch = $scratchPath
    matrix = (Join-Path $launcherDir 'matrix.json')
    tool_versions = [ordered]@{
        ruff = $ruff.version
        ruff_digest = $ruff.digest
        pyright = $pyright.version
        powershell = $powershell.version
    }
    counts = [ordered]@{
        cases = $ledgerCases.Count
        pass = ($ledgerCases.Count - $failures.Count)
        fail = $failures.Count
        setup_errors = $setupErrors.Count
        mismatches = $totalMismatches
    }
    cases = @($ledgerCases.ToArray())
}
Write-Utf8NoBom -Path (Join-Path $scratchPath 'replay-ledger.json') -Text ($ledger | ConvertTo-Json -Depth 18)
if ($VerificationState) {
    $summary = New-VerificationSummary -Ledger $ledger `
        -VerificationRecords @($ledgerCases | Where-Object { $_.verification }) `
        -BinaryDigest (Get-Sha256Hex -Path $binaryPath)
    Write-Utf8NoBom -Path (Join-Path $scratchPath 'verification-summary.json') -Text ($summary | ConvertTo-Json -Depth 14)
}

$markdown = New-Object 'System.Collections.Generic.List[string]'
$markdown.Add('# Cold planner replay ledger')
$markdown.Add('')
$markdown.Add(("Cases: {0} · Pass: {1} · Fail: {2} · Mismatches: {3}" -f $ledger.counts.cases, $ledger.counts.pass, $ledger.counts.fail, $ledger.counts.mismatches))
$markdown.Add('')
foreach ($record in $ledgerCases) {
    $markdown.Add("## $($record.case_id) — $($record.verdict)")
    $markdown.Add('')
    $markdown.Add(("Family: {0} · Dimension: {1} · Boundary: {2} · Expected-red: {3} · Intentional-gap: {4}" -f $record.family, $record.dimension, $record.boundary, $record.expected_red, $record.intentional_gap))
    $markdown.Add('')
    if (@($record.mismatches).Count -gt 0) {
        foreach ($mismatch in $record.mismatches) {
            $markdown.Add('- MISMATCH ' + $mismatch.row_id + ': expected ' + $mismatch.expected + ', observed ' + $mismatch.observed)
        }
    } else {
        $markdown.Add('- All normalized matrix rows match; no unexplained mismatch.')
    }
    foreach ($delta in @($record.explained_invocation_deltas)) {
        $markdown.Add('- Explained invocation difference: ' + $delta)
    }
    $markdown.Add('')
}
Write-Utf8NoBom -Path (Join-Path $scratchPath 'replay-ledger.md') -Text (($markdown -join "`n") + "`n")

Write-Output ("CASES={0} PASS={1} FAIL={2} SETUP_ERRORS={3} MISMATCHES={4}" -f $ledger.counts.cases, $ledger.counts.pass, $ledger.counts.fail, $ledger.counts.setup_errors, $ledger.counts.mismatches)
Write-Output ("LEDGER={0}" -f (Join-Path $scratchPath 'replay-ledger.json'))
if ($VerificationState) {
    Write-Output ("SUMMARY={0}" -f (Join-Path $scratchPath 'verification-summary.json'))
}
if ($setupError) {
    [Console]::Error.WriteLine("SETUP_ERROR (never a pass): $setupError")
    exit 2
}
if ($failures.Count -gt 0) {
    [Console]::Error.WriteLine(("Observed outcomes did not match {0} case oracle(s); see the ledger." -f $failures.Count))
    exit 1
}
exit 0
