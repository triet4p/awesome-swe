[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Binary,
    [Parameter(Mandatory = $true)][string]$Scratch,
    [Parameter(Mandatory = $true)][ValidateSet('Replay', 'Tui', 'Headless')][string]$Mode,
    [string]$Omp = '',
    [string]$Profile = '',
    [int]$TurnTimeoutSeconds = 120,
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$launcherDir = [System.IO.Path]::GetFullPath($PSScriptRoot)
. (Join-Path $launcherDir 'replay-lib.ps1')
. (Join-Path $launcherDir 'live-lib.ps1')
. (Join-Path $launcherDir 'live-cases.ps1')

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $launcherDir '..\..'))
$scratchPath = [System.IO.Path]::GetFullPath($Scratch)
if (Test-PathUnder -Path $scratchPath -Root $launcherDir) {
    [Console]::Error.WriteLine('SETUP_ERROR (never a pass): scratch_must_be_outside_fixture_directory')
    exit 2
}
if (-not (Test-Path -LiteralPath $scratchPath)) {
    New-Item -ItemType Directory -Path $scratchPath -Force | Out-Null
}
$reportPath = Join-Path $scratchPath 'omp-acceptance-report.json'
$matrixPath = Join-Path $launcherDir 'matrix.json'
$binaryPath = [System.IO.Path]::GetFullPath($Binary)
$ompPath = if ($Omp) { [System.IO.Path]::GetFullPath($Omp) } else { '' }
$profilePath = if ($Profile) { [System.IO.Path]::GetFullPath($Profile) } else { '' }
$matrix = Get-Content -LiteralPath $matrixPath -Raw | ConvertFrom-Json
$roots = @($scratchPath, $repoRoot, $launcherDir, $binaryPath, $ompPath, $profilePath)
$layer = if ($Mode -eq 'Replay') { 'replay' } else { 'live' }

if ($SelfTest) {
    $failures = New-Object 'System.Collections.Generic.List[string]'
    $passRow = New-CaseRow -Id 'selftest-row' -Criterion 'selftest' -Title 'selftest row' -Channel 'selftest' `
        -Verdict 'pass' -Reason '' -Metrics @{ value = 1 } -Oracle 'selftest'
    $dropped = New-AcceptanceReport -Mode 'Replay' -Layer 'replay' -PlannedCases 2 -Cases @($passRow)
    if ($dropped.verdict -ne 'setup_error' -or $dropped.exit_code -ne 2 -or ([string]$dropped['reason']) -ne 'planned_case_count_mismatch') {
        $failures.Add('planned_count_dropped_row_not_setup_error')
    }
    $zeroPlanned = New-AcceptanceReport -Mode 'Replay' -Layer 'replay' -PlannedCases 0 -Cases @()
    if ($zeroPlanned.verdict -ne 'setup_error' -or $zeroPlanned.exit_code -ne 2) {
        $failures.Add('planned_count_zero_not_setup_error')
    }
    $valid = New-AcceptanceReport -Mode 'Replay' -Layer 'replay' -PlannedCases 1 -Cases @($passRow)
    if ($valid.verdict -ne 'pass' -or $valid.exit_code -ne 0) {
        $failures.Add('planned_count_valid_not_pass')
    }
    $leakReport = New-AcceptanceReport -Mode 'Replay' -Layer 'replay' -PlannedCases 1 -Cases @($passRow) `
        -Notes @('SYNTHETIC-CANARY-selftest')
    $leakPath = Join-Path $scratchPath 'self-test-leak-report.json'
    $written = Write-AcceptanceReport -Report $leakReport -Path $leakPath -Roots $roots
    if ($null -ne $written.Report) { $leakReport = $written.Report }
    $summaryText = @(Write-ReportSummary -Report $leakReport -ReportPath $leakPath) -join "`n"
    Write-Output $summaryText
    if ($written.Ok) { $failures.Add('redaction_leak_not_detected') }
    if ($leakReport.verdict -ne 'setup_error' -or [int]$leakReport.exit_code -ne 2) {
        $failures.Add('redaction_in_memory_not_setup_error')
    }
    if ($summaryText -match '(?m)^VERDICT=pass$' -or $summaryText -notmatch '(?m)^VERDICT=setup_error$') {
        $failures.Add('redaction_console_summary_disagrees')
    }
    $fileReport = $null
    try { $fileReport = Get-Content -LiteralPath $leakPath -Raw | ConvertFrom-Json } catch { }
    if ($null -eq $fileReport -or $fileReport.verdict -ne 'setup_error' -or [int]$fileReport.exit_code -ne 2 -or
        [string]$fileReport.reason -ne 'redaction_scan_failed' -or [string]$fileReport.canary_scan.status -ne 'fail') {
        $failures.Add('redaction_file_report_not_fallback')
    }
    if ($failures.Count -gt 0) {
        Write-Output ("SELFTEST=fail failures={0}" -f ($failures.ToArray() -join ','))
        exit 2
    }
    Write-Output 'SELFTEST=pass planned_count_guard=setup_error redaction_summary=setup_error'
    exit 0
}

function Get-BinaryInfo {
    param([Parameter(Mandatory = $true)][string]$BinaryPath)
    if (-not (Test-Path -LiteralPath $BinaryPath -PathType Leaf)) {
        return [pscustomobject]@{ Ok = $false; Reason = 'binary_missing'; Version = ''; Sha256 = '' }
    }
    $sha = Get-Sha256Hex -Path $BinaryPath
    $run = Invoke-Process -FilePath $BinaryPath -Arguments @('--version') `
        -WorkingDirectory (Split-Path -Parent $BinaryPath) -TimeoutMs 20000
    if ($run.TimedOut) {
        return [pscustomobject]@{ Ok = $false; Reason = 'binary_version_timeout'; Version = ''; Sha256 = $sha }
    }
    $line = (($run.StdOut -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -First 1)
    if ($null -eq $line) { $line = '' }
    $line = ([string]$line).Trim()
    if ($run.ExitCode -ne 0 -or $line -notmatch '^aw-swe \d+\.\d+\.\d+') {
        return [pscustomobject]@{ Ok = $false; Reason = 'binary_version_unrecognized'; Version = ''; Sha256 = $sha }
    }
    return [pscustomobject]@{ Ok = $true; Reason = ''; Version = $line; Sha256 = $sha }
}

function Get-ToolVersion {
    param([string]$FilePath, [string[]]$Arguments = @('--version'))
    if (-not $FilePath) { return '' }
    $run = Invoke-Process -FilePath $FilePath -Arguments $Arguments -TimeoutMs 15000
    if ($run.TimedOut -or $run.ExitCode -ne 0) { return '' }
    $line = (($run.StdOut -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -First 1)
    if ($null -eq $line) { return '' }
    return ([string]$line).Trim()
}

function Invoke-BunSuiteCase {
    param(
        [Parameter(Mandatory = $true)]$Case,
        [Parameter(Mandatory = $true)][string]$BunPath,
        [Parameter(Mandatory = $true)][string]$MirrorRoot,
        [Parameter(Mandatory = $true)][hashtable]$Environment
    )
    $arguments = @('test') + @($Case.suites)
    $run = Invoke-Process -FilePath $BunPath -Arguments $arguments -WorkingDirectory $MirrorRoot `
        -Environment $Environment -TimeoutMs 240000
    $text = Remove-Ansi -Text ($run.StdOut + "`n" + $run.StdErr)
    $pass = 0
    $fail = 0
    $ran = -1
    if ($text -match '(?m)^\s*(\d+) pass\b') { $pass = [int]$Matches[1] }
    if ($text -match '(?m)^\s*(\d+) fail\b') { $fail = [int]$Matches[1] }
    if ($text -match 'Ran (\d+) tests across') { $ran = [int]$Matches[1] }
    $expected = [int]$Case.expected_tests
    $verdict = 'pass'
    $reason = ''
    if ($run.TimedOut) {
        $verdict = 'fail'; $reason = 'timeout'
    } elseif ($run.ExitCode -ne 0 -and $pass -eq 0 -and $fail -eq 0) {
        $verdict = 'fail'; $reason = 'suite_error'
    } elseif ($run.ExitCode -ne 0 -or $fail -gt 0) {
        $verdict = 'fail'; $reason = 'test_failures'
    } elseif ($pass -ne $expected -or $ran -ne $expected) {
        $verdict = 'fail'; $reason = 'oracle_mismatch'
    }
    $metrics = @{
        pass = $pass
        fail = $fail
        expected_tests = $expected
        ran = $ran
        exit_code = $run.ExitCode
        timed_out = [bool]$run.TimedOut
        elapsed_ms = $run.ElapsedMs
    }
    return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'replay_bun' `
        -Verdict $verdict -Reason $reason -Metrics $metrics -Oracle $Case.oracle
}

function Invoke-LifecycleSuiteCase {
    param(
        [Parameter(Mandatory = $true)]$Case,
        [Parameter(Mandatory = $true)][string]$MirrorRoot,
        [Parameter(Mandatory = $true)][string]$PwshPath
    )
    $scriptPath = Join-Path $MirrorRoot ($Case.script.Replace('/', '\'))
    $run = Invoke-Process -FilePath $PwshPath -Arguments @('-NoProfile', '-File', $scriptPath) `
        -WorkingDirectory $MirrorRoot -TimeoutMs 360000
    $text = Remove-Ansi -Text ($run.StdOut + "`n" + $run.StdErr)
    $checks = -1
    if ($text -match 'ALL (\d+) CHECKS PASSED') { $checks = [int]$Matches[1] }
    $failedAssertion = $text -match 'ASSERT FAILED|FAILED:'
    $minimum = [int]$Case.min_checks
    $verdict = 'pass'
    $reason = ''
    if ($run.TimedOut) {
        $verdict = 'fail'; $reason = 'timeout'
    } elseif ($run.ExitCode -ne 0 -or $failedAssertion) {
        $verdict = 'fail'; $reason = 'lifecycle_check_failed'
    } elseif ($checks -lt $minimum) {
        $verdict = 'fail'; $reason = 'oracle_mismatch'
    }
    $metrics = @{
        checks_passed = $checks
        min_checks = $minimum
        exit_code = $run.ExitCode
        timed_out = [bool]$run.TimedOut
        elapsed_ms = $run.ElapsedMs
    }
    return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'replay_pwsh' `
        -Verdict $verdict -Reason $reason -Metrics $metrics -Oracle $Case.oracle
}

function New-CargoWorkspaceMirror {
    param(
        [Parameter(Mandatory = $true)][string]$SourceRoot,
        [Parameter(Mandatory = $true)][string]$MirrorRoot
    )
    if (Test-Path -LiteralPath $MirrorRoot) { Remove-Item -LiteralPath $MirrorRoot -Recurse -Force }
    New-Item -ItemType Directory -Path $MirrorRoot -Force | Out-Null
    foreach ($file in @('Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml')) {
        Copy-Item -LiteralPath (Join-Path $SourceRoot $file) -Destination (Join-Path $MirrorRoot $file) -Force
    }
    if (Test-Path -LiteralPath (Join-Path $SourceRoot '.cargo') -PathType Container) {
        Copy-Item -LiteralPath (Join-Path $SourceRoot '.cargo') -Destination (Join-Path $MirrorRoot '.cargo') -Recurse -Force
    }
    foreach ($directory in @('crates', 'xtask', 'rules', 'skills', 'schema', 'tools', 'fixtures')) {
        Copy-Item -LiteralPath (Join-Path $SourceRoot $directory) -Destination (Join-Path $MirrorRoot $directory) -Recurse -Force
    }
    return $MirrorRoot
}

function Invoke-CargoSuiteCase {
    param(
        [Parameter(Mandatory = $true)]$Case,
        [string]$CargoPath,
        [Parameter(Mandatory = $true)][string]$SourceRoot,
        [Parameter(Mandatory = $true)][string]$BinaryPath,
        [Parameter(Mandatory = $true)][string]$ScratchPath
    )
    $requiredRustInputs = @(
        'Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml',
        ('crates\' + $Case.package + '\Cargo.toml'),
        'xtask\Cargo.toml',
        'crates', 'xtask', 'rules', 'skills', 'schema', 'tools', 'fixtures'
    )
    $missingRust = @($requiredRustInputs | Where-Object {
            -not (Test-Path -LiteralPath (Join-Path $SourceRoot $_))
        })
    if ($missingRust.Count -gt 0) {
        return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'replay_cargo_source_coupled' `
            -Verdict 'unmeasured' -Reason 'rust_sources_unavailable' `
            -Metrics @{ source_coupled = $true; candidate_binary_evidence = $false } -Oracle $Case.oracle
    }
    if (-not $CargoPath) {
        return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'replay_cargo_source_coupled' `
            -Verdict 'unmeasured' -Reason 'cargo_unavailable' `
            -Metrics @{ source_coupled = $true; candidate_binary_evidence = $false } -Oracle $Case.oracle
    }
    if ($Case.source_coupled -and -not (Test-PathUnder -Path $BinaryPath -Root $SourceRoot)) {
        return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'replay_cargo_source_coupled' `
            -Verdict 'unmeasured' -Reason 'rust_leg_requires_source_tree_binary' `
            -Metrics @{ source_coupled = $true; candidate_binary_evidence = $false } -Oracle $Case.oracle
    }
    $mirrorRoot = Join-Path $ScratchPath 'rust-workspace'
    $targetDir = Join-Path $ScratchPath 'cargo-target'
    try {
        [void](New-CargoWorkspaceMirror -SourceRoot $SourceRoot -MirrorRoot $mirrorRoot)
        if (-not (Test-Path -LiteralPath $targetDir)) {
            New-Item -ItemType Directory -Path $targetDir -Force | Out-Null
        }
    } catch {
        return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'replay_cargo_source_coupled' `
            -Verdict 'setup_error' -Reason 'rust_mirror_failed' `
            -Metrics @{ source_coupled = $true; candidate_binary_evidence = $false } -Oracle $Case.oracle
    }
    $arguments = @('test', '-p', [string]$Case.package, '--test', [string]$Case.test_target, '--locked')
    $run = Invoke-Process -FilePath $CargoPath -Arguments $arguments -WorkingDirectory $mirrorRoot `
        -Environment @{ CARGO_TARGET_DIR = $targetDir } -TimeoutMs 360000
    $text = Remove-Ansi -Text ($run.StdOut + "`n" + $run.StdErr)
    $passed = 0
    $failed = 0
    $allOk = $true
    $blocks = 0
    foreach ($match in [regex]::Matches($text, '(?m)^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed;')) {
        $blocks += 1
        if ($match.Groups[1].Value -ne 'ok') { $allOk = $false }
        $passed += [int]$match.Groups[2].Value
        $failed += [int]$match.Groups[3].Value
    }
    $expected = [int]$Case.expected_tests
    $verdict = 'pass'
    $reason = ''
    if ($run.TimedOut) {
        $verdict = 'fail'; $reason = 'timeout'
    } elseif ($run.ExitCode -ne 0 -and $blocks -eq 0) {
        $verdict = 'fail'; $reason = 'cargo_error'
    } elseif ($run.ExitCode -ne 0 -or -not $allOk -or $failed -gt 0) {
        $verdict = 'fail'; $reason = 'test_failures'
    } elseif ($passed -ne $expected) {
        $verdict = 'fail'; $reason = 'oracle_mismatch'
    }
    $metrics = @{
        pass = $passed
        fail = $failed
        expected_tests = $expected
        result_blocks = $blocks
        exit_code = $run.ExitCode
        timed_out = [bool]$run.TimedOut
        elapsed_ms = $run.ElapsedMs
        source_coupled = $true
        candidate_binary_evidence = $false
        cargo_target_dir_under_scratch = [bool](Test-PathUnder -Path $targetDir -Root $ScratchPath)
        rust_workspace_under_scratch = [bool](Test-PathUnder -Path $mirrorRoot -Root $ScratchPath)
    }
    return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'replay_cargo_source_coupled' `
        -Verdict $verdict -Reason $reason -Metrics $metrics -Oracle $Case.oracle
}

function Invoke-ReplayAcceptance {
    param(
        [Parameter(Mandatory = $true)]$Matrix,
        [Parameter(Mandatory = $true)][string]$MatrixPath,
        [Parameter(Mandatory = $true)][string]$BinaryPath,
        [Parameter(Mandatory = $true)][string]$ScratchPath,
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [Parameter(Mandatory = $true)][string]$LauncherDir
    )
    $preconditions = New-Object 'System.Collections.Generic.List[object]'
    $binaryInfo = Get-BinaryInfo -BinaryPath $BinaryPath
    $preconditions.Add([ordered]@{
            id = 'binary_present_and_versioned'
            status = if ($binaryInfo.Ok) { 'pass' } else { 'fail' }
            reason = $binaryInfo.Reason
        })
    $bunPath = Find-Executable -Names @('bun.exe', 'bun')
    $gitPath = Find-Executable -Names @('git.exe', 'git')
    $cargoPath = Find-Executable -Names @('cargo.exe', 'cargo')
    $ruffPath = if ($env:AW_SWE_FEEDBACK_RUNNER) {
        [System.IO.Path]::GetFullPath($env:AW_SWE_FEEDBACK_RUNNER)
    } else {
        Find-Executable -Names @('ruff.exe', 'ruff')
    }
    if ($ruffPath -and -not (Test-Path -LiteralPath $ruffPath -PathType Leaf)) { $ruffPath = $null }
    $pwshPath = (Get-Process -Id $PID).Path
    $preconditions.Add([ordered]@{
            id = 'bun_available'
            status = if ($bunPath) { 'pass' } else { 'fail' }
            reason = if ($bunPath) { '' } else { 'bun_missing' }
        })
    $preconditions.Add([ordered]@{
            id = 'git_available'
            status = if ($gitPath) { 'pass' } else { 'fail' }
            reason = if ($gitPath) { '' } else { 'git_missing' }
        })
    $preconditions.Add([ordered]@{
            id = 'ruff_available'
            status = if ($ruffPath) { 'pass' } else { 'fail' }
            reason = if ($ruffPath) { '' } else { 'ruff_missing' }
        })
    $requiredTests = @(
        'observer.test.ts', 'session.test.ts', 'batch-client.test.ts', 'protocol.test.ts',
        'feedback-rust.integration.test.ts', 'preview-rust.integration.test.ts',
        'correlation.test.ts', 'file-caller-source.test.ts', 'delivery.test.ts',
        'delivery-routing-cases.ts', 'guidance.test.ts', 'feedback-view.test.ts',
        'install-lifecycle.ps1'
    )
    $testsDir = Join-Path $RepoRoot 'integrations\omp\tests'
    $missingTest = @($requiredTests | Where-Object {
            -not (Test-Path -LiteralPath (Join-Path $testsDir $_) -PathType Leaf)
        })
    $preconditions.Add([ordered]@{
            id = 'test_suites_present'
            status = if ($missingTest.Count -eq 0) { 'pass' } else { 'fail' }
            reason = if ($missingTest.Count -eq 0) { '' } else { 'tests_not_shipped' }
        })
    $catalogInputs = @('.swe/policy.toml', 'tools/python-floor.lock', 'tools/ruff.lock')
    $missingCatalog = @($catalogInputs | Where-Object {
            -not (Test-Path -LiteralPath (Join-Path $RepoRoot ($_.Replace('/', '\'))) -PathType Leaf)
        })
    $preconditions.Add([ordered]@{
            id = 'catalog_inputs_present'
            status = if ($missingCatalog.Count -eq 0) { 'pass' } else { 'fail' }
            reason = if ($missingCatalog.Count -eq 0) { '' } else { 'catalog_inputs_missing' }
        })
    $extensionModules = @('integrations/omp/index.ts', 'integrations/omp/install-extension.ps1', 'integrations/omp/install-extension-core.ps1')
    $missingModules = @($extensionModules | Where-Object {
            -not (Test-Path -LiteralPath (Join-Path $RepoRoot ($_.Replace('/', '\'))) -PathType Leaf)
        })
    $preconditions.Add([ordered]@{
            id = 'extension_modules_present'
            status = if ($missingModules.Count -eq 0) { 'pass' } else { 'fail' }
            reason = if ($missingModules.Count -eq 0) { '' } else { 'extension_modules_missing' }
        })
    $preconditions.Add([ordered]@{
            id = 'stable_installer_copy_present'
            status = if (Test-Path -LiteralPath (Join-Path $RepoRoot 'install.ps1') -PathType Leaf) { 'pass' } else { 'fail' }
            reason = if (Test-Path -LiteralPath (Join-Path $RepoRoot 'install.ps1') -PathType Leaf) { '' } else { 'stable_installer_missing' }
        })
    $toolchain = [ordered]@{
        pwsh = [string]$PSVersionTable.PSVersion
        bun = Get-ToolVersion -FilePath $bunPath
        git = (Get-ToolVersion -FilePath $gitPath) -replace '^git version\s+', ''
        ruff = Get-ToolVersion -FilePath $ruffPath
        cargo = Get-ToolVersion -FilePath $cargoPath
    }
    $failed = @($preconditions | Where-Object { $_.status -ne 'pass' })
    $planned = @($Matrix.replay.cases).Count
    if ($failed.Count -gt 0) {
        return New-AcceptanceReport -Mode 'Replay' -Layer 'replay' `
            -BinaryVersion $binaryInfo.Version -BinarySha256 $binaryInfo.Sha256 -Toolchain $toolchain `
            -Preconditions @($preconditions.ToArray()) -Cases @() -PlannedCases $planned `
            -ForcedSetupReason ([string]$failed[0].reason) `
            -Notes @('Replay requires the shipped test suites, catalog inputs, extension modules and stable installer copy; a missing input is setup_error, never pass.')
    }
    try {
        $fixture = New-GitFixture -Root (Join-Path $ScratchPath 'fixture-repo') -SourceRoot $RepoRoot `
            -Binary $BinaryPath -CatalogSubset ([string]$Matrix.catalog_subset)
    } catch {
        return New-AcceptanceReport -Mode 'Replay' -Layer 'replay' `
            -BinaryVersion $binaryInfo.Version -BinarySha256 $binaryInfo.Sha256 -Toolchain $toolchain `
            -Preconditions @($preconditions.ToArray()) -Cases @() -PlannedCases $planned `
            -ForcedSetupReason 'fixture_build_failed' `
            -Notes @('The launcher could not build its Git fixture under -Scratch.')
    }
    try {
        $mirror = New-ReplayWorkspace -SourceRoot $RepoRoot -MirrorRoot (Join-Path $ScratchPath 'replay-workspace')
    } catch {
        return New-AcceptanceReport -Mode 'Replay' -Layer 'replay' `
            -BinaryVersion $binaryInfo.Version -BinarySha256 $binaryInfo.Sha256 -Toolchain $toolchain `
            -Preconditions @($preconditions.ToArray()) -Cases @() -PlannedCases $planned `
            -ForcedSetupReason 'mirror_build_failed' `
            -Notes @('The launcher could not mirror the tested inputs under -Scratch.')
    }
    $caseEnv = @{
        AW_SWE_FEEDBACK_BINARY = $BinaryPath
        AW_SWE_FEEDBACK_ROOT = $fixture.Root
        AW_SWE_FEEDBACK_RUNNER = $ruffPath
        AW_SWE_PREVIEW_BINARY = $BinaryPath
        AW_SWE_PREVIEW_ROOT = $fixture.Root
    }
    $cases = New-Object 'System.Collections.Generic.List[object]'
    foreach ($case in @($Matrix.replay.cases)) {
        [Console]::Out.WriteLine(("RUN={0}" -f $case.id))
        switch ([string]$case.runner) {
            'bun' {
                $cases.Add((Invoke-BunSuiteCase -Case $case -BunPath $bunPath -MirrorRoot $mirror.Root -Environment $caseEnv))
            }
            'pwsh' {
                $cases.Add((Invoke-LifecycleSuiteCase -Case $case -MirrorRoot $mirror.Root -PwshPath $pwshPath))
            }
            'cargo' {
                $cases.Add((Invoke-CargoSuiteCase -Case $case -CargoPath $cargoPath -SourceRoot $RepoRoot -BinaryPath $BinaryPath -ScratchPath $ScratchPath))
            }
            default {
                $cases.Add((New-CaseRow -Id $case.id -Criterion $case.criterion -Title $case.title -Channel 'replay' `
                            -Verdict 'setup_error' -Reason 'unknown_case_runner' -Oracle $case.oracle))
            }
        }
    }
    $fixtureInfo = [ordered]@{
        repo = 'fixture-repo'
        base_oid = $fixture.BaseOid
        head_oid = $fixture.HeadOid
        catalog_subset_sha256 = Get-TextSha256 -Text ([string]$Matrix.catalog_subset)
        source_digest = $mirror.SourceDigest
        matrix_sha256 = Get-Sha256Hex -Path $MatrixPath
    }
    return New-AcceptanceReport -Mode 'Replay' -Layer 'replay' `
        -BinaryVersion $binaryInfo.Version -BinarySha256 $binaryInfo.Sha256 -Toolchain $toolchain `
        -Preconditions @($preconditions.ToArray()) -Fixture $fixtureInfo -Cases @($cases.ToArray()) `
        -PlannedCases $planned `
        -Notes @(
        'Replay is a deterministic lower layer over the shipped Bun, PowerShell and Rust suites; it does not claim live OMP, TTY, model turns, real child channels or CAS.',
        'The launcher mirrors tested inputs, builds its Git fixture, and writes cargo build output, fixtures, profiles and sinks under -Scratch; the source checkout or ZIP extraction is not written to by the launcher (Cargo may use its own host CARGO_HOME cache).',
        'The Rust observer_batch case is source-coupled: it compiles a scratch mirror of the crate sources into <Scratch>/cargo-target and its pass verdict is not candidate-binary evidence.'
    )
}

$report = $null
try {
    if ($Mode -eq 'Replay') {
        $report = Invoke-ReplayAcceptance -Matrix $matrix -MatrixPath $matrixPath -BinaryPath $binaryPath `
            -ScratchPath $scratchPath -RepoRoot $repoRoot -LauncherDir $launcherDir
    } else {
        $report = Invoke-LiveAcceptance -Matrix $matrix -MatrixPath $matrixPath -Mode $Mode -BinaryPath $binaryPath `
            -ScratchPath $scratchPath -RepoRoot $repoRoot -LauncherDir $launcherDir -OmpPath $ompPath -ProfilePath $profilePath `
            -TurnTimeoutSeconds $TurnTimeoutSeconds
    }
} catch {
    $detail = ConvertTo-FilteredDetail -Text $_.Exception.Message -Roots $roots
    $report = New-AcceptanceReport -Mode $Mode -Layer $layer -Toolchain @{} -Preconditions @() -PlannedCases 0 `
        -ForcedSetupReason 'unexpected_launcher_error'
    $report['detail'] = $detail
}

$written = Write-AcceptanceReport -Report $report -Path $reportPath -Roots $roots
if ($null -ne $written.Report) { $report = $written.Report }
Write-ReportSummary -Report $report -ReportPath $reportPath
if (-not $written.Ok) {
    [Console]::Error.WriteLine('SETUP_ERROR (never a pass): redaction_scan_failed')
    exit 2
}
$exitCode = [int]$report.exit_code
if ($exitCode -eq 2) {
    $reason = if ($report.Contains('reason')) { [string]$report.reason } else { 'setup_error' }
    [Console]::Error.WriteLine(("SETUP_ERROR (never a pass): {0}" -f $reason))
} elseif ($exitCode -eq 3) {
    [Console]::Error.WriteLine('UNMEASURED (not a pass): required cases were not measured; see the report.')
} elseif ($exitCode -eq 1) {
    [Console]::Error.WriteLine('FAILED: observed outcomes did not match the matrix oracle(s); see the report.')
}
exit $exitCode
