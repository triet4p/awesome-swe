[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Binary,

    [Parameter(Mandatory = $true)]
    [string]$Scratch,

    [Parameter(Mandatory = $true)]
    [string]$Output
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. (Join-Path $PSScriptRoot 'replay-support.ps1')
$script:Calls = New-Object 'System.Collections.Generic.List[object]'
$script:Cases = New-Object 'System.Collections.Generic.List[object]'
$script:CallNumber = 0
$script:SetupError = $null
$script:SourceEvidenceCache = @{}
$script:ActiveEnvironmentProfile = 'owner-process-inherited'
$script:SystemRoot = $env:SystemRoot
$script:WrongRuffSha256 = $null
$script:SentinelEvidence = $null
$script:GateProfile = $null

function Get-FullPath {
    param([string]$Path)
    if (-not [System.IO.Path]::IsPathRooted($Path)) {
        throw "Path must be absolute: $Path"
    }
    return [System.IO.Path]::GetFullPath($Path)
}

function Test-ChildPath {
    param([string]$Parent, [string]$Candidate)
    $prefix = $Parent.TrimEnd([char[]]@('\', '/')) + [System.IO.Path]::DirectorySeparatorChar
    return $Candidate.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)
}

function Write-Utf8NoBom {
    param([string]$Path, [string]$Text)
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    [System.IO.File]::WriteAllText($Path, $Text, [System.Text.UTF8Encoding]::new($false))
}

function Invoke-Recorded {
    param(
        [string]$Label,
        [string]$Executable,
        [string[]]$Arguments,
        [string]$WorkingDirectory
    )

    $script:CallNumber++
    $callId = '{0:D3}-{1}' -f $script:CallNumber, $Label
    $items = @()
    $nativeExit = $null
    $launchError = $null
    Push-Location -LiteralPath $WorkingDirectory
    $previousErrorAction = $ErrorActionPreference
    try {
        $ErrorActionPreference = 'Continue'
        $items = & $Executable @Arguments 2>&1
        $nativeExit = $LASTEXITCODE
    } catch {
        $launchError = $_.Exception.Message
    } finally {
        $ErrorActionPreference = $previousErrorAction
        Pop-Location
    }

    $text = (@($items | ForEach-Object { [string]$_ }) -join [Environment]::NewLine)
    $call = [ordered]@{
        call_id = $callId
        executable = $Executable
        argv = @($Arguments)
        cwd = $WorkingDirectory
        exit = $nativeExit
        output = $text
        launch_error = $launchError
        environment_profile = $script:ActiveEnvironmentProfile
    }
    $script:Calls.Add([pscustomobject]$call)
    return [pscustomobject]$call
}

function Assert-NativeExit {
    param([object]$Call, [int]$Expected, [string]$Purpose)
    if ($null -eq $Call.exit -or [int]$Call.exit -ne $Expected) {
        throw "$Purpose did not complete with exit $Expected; call=$($Call.call_id), observed=$($Call.exit)"
    }
}

function Add-Case {
    param(
        [string]$Id,
        [string]$Oracle,
        [object]$Call,
        [object]$ExpectedExit,
        [object]$BaseOid = $null,
        [object]$HeadOid = $null,
        [object]$Facts = $null,
        [object]$ExpectationMet = $null,
        [string]$Note = '',
        [object]$ScopeOid = $null,
        [string]$FixtureRepoPath = ''
    )
    $provenance = Get-CaseProvenance -Id $Id -BaseOid $BaseOid -HeadOid $HeadOid -ScopeOid $ScopeOid -FixtureRepoPath $FixtureRepoPath
    $case = [ordered]@{
        id = $Id
        oracle = $Oracle
        command_id = if ($null -eq $Call) { $null } else { $Call.call_id }
        expected_exit = $ExpectedExit
        observed_exit = if ($null -eq $Call) { $null } else { $Call.exit }
        base_oid = $BaseOid
        head_oid = $HeadOid
        scope_oid = $ScopeOid
        consumer_id = $provenance.consumer_id
        consumer = $provenance.consumer
        policy_source = $provenance.policy_source
        policy_ref_oid = $provenance.policy_ref_oid
        policy_probe = $provenance.policy_probe
        fixture_sources = $provenance.fixture_sources
        generated_fixture = $provenance.generated_fixture
        authority = $provenance.authority
        workload = $provenance.workload
        runner_profile = if ($null -eq $Call) { $script:ActiveEnvironmentProfile } else { $Call.environment_profile }
        facts = $Facts
        expectation_met = $ExpectationMet
        note = $Note
    }
    $script:Cases.Add([pscustomobject]$case)
}

function Get-RepoPath {
    param([string]$Relative)
    $nativeRelative = $Relative.Replace('/', [string][System.IO.Path]::DirectorySeparatorChar)
    return Join-Path $repoRoot $nativeRelative
}

function Copy-InputFile {
    param([string]$RelativeSource, [string]$Destination)
    $source = Get-RepoPath $RelativeSource
    $destinationParent = Split-Path -Parent $Destination
    if (-not (Test-Path -LiteralPath $destinationParent)) {
        New-Item -ItemType Directory -Path $destinationParent -Force | Out-Null
    }
    Copy-Item -LiteralPath $source -Destination $Destination -Force
}

function Copy-InputTree {
    param([string]$RelativeSource, [string]$Destination)
    $source = Get-RepoPath $RelativeSource
    if (-not (Test-Path -LiteralPath $Destination)) {
        New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    }
    Get-ChildItem -LiteralPath $source -Force | Copy-Item -Destination $Destination -Recurse -Force
}

function Initialize-Repo {
    param([string]$Name)
    $path = Join-Path $runScratch $Name
    New-Item -ItemType Directory -Path $path -Force | Out-Null
    $call = Invoke-Recorded -Label "$Name-git-init" -Executable $gitPath -Arguments @('init', '--quiet', '--initial-branch=main', '--object-format=sha1', $path) -WorkingDirectory $runScratch
    Assert-NativeExit $call 0 'git init'
    foreach ($setting in @(
        @('core.autocrlf', 'false'),
        @('core.filemode', 'false'),
        @('commit.gpgsign', 'false'),
        @('user.name', 'Baseline Fixture'),
        @('user.email', 'fixture@example.invalid'),
        @('core.hooksPath', $emptyHooks)
    )) {
        $config = Invoke-Recorded -Label "$Name-git-config" -Executable $gitPath -Arguments @('-C', $path, 'config', $setting[0], $setting[1]) -WorkingDirectory $runScratch
        Assert-NativeExit $config 0 'git config'
    }
    return $path
}

function Commit-Repo {
    param([string]$Path, [string]$Message, [int]$Sequence)
    $stamp = if ($Sequence -eq 0) { '2001-01-01T00:00:00Z' } elseif ($Sequence -eq 1) { '2001-01-01T00:00:01Z' } else { '2001-01-01T00:00:02Z' }
    $timestamp = [DateTime]::Parse($stamp).ToUniversalTime()
    $gitPrefix = (Join-Path $Path '.git').TrimEnd([char[]]@('\', '/')) + [System.IO.Path]::DirectorySeparatorChar
    foreach ($file in Get-ChildItem -LiteralPath $Path -File -Recurse -Force) {
        if (-not $file.FullName.StartsWith($gitPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            [System.IO.File]::SetLastWriteTimeUtc($file.FullName, $timestamp)
        }
    }

    $add = Invoke-Recorded -Label 'git-add' -Executable $gitPath -Arguments @('-C', $Path, 'add', '--all') -WorkingDirectory $runScratch
    Assert-NativeExit $add 0 'git add'

    $stamp = if ($Sequence -eq 0) { '2001-01-01T00:00:00Z' } elseif ($Sequence -eq 1) { '2001-01-01T00:00:01Z' } else { '2001-01-01T00:00:02Z' }
    $priorEnvironment = [System.Environment]::GetEnvironmentVariables('Process')
    $oldValues = @{}
    foreach ($name in @(
        'GIT_AUTHOR_NAME', 'GIT_AUTHOR_EMAIL', 'GIT_COMMITTER_NAME',
        'GIT_COMMITTER_EMAIL', 'GIT_AUTHOR_DATE', 'GIT_COMMITTER_DATE'
    )) {
        $oldValues[$name] = [ordered]@{
            present = $priorEnvironment.Contains($name)
            value = [System.Environment]::GetEnvironmentVariable($name, 'Process')
        }
    }
    try {
        $env:GIT_AUTHOR_NAME = 'Baseline Fixture'
        $env:GIT_AUTHOR_EMAIL = 'fixture@example.invalid'
        $env:GIT_COMMITTER_NAME = 'Baseline Fixture'
        $env:GIT_COMMITTER_EMAIL = 'fixture@example.invalid'
        $env:GIT_AUTHOR_DATE = $stamp
        $env:GIT_COMMITTER_DATE = $stamp
        $commit = Invoke-Recorded -Label 'git-commit' -Executable $gitPath -Arguments @('-C', $Path, 'commit', '--quiet', '--no-gpg-sign', '-m', $Message) -WorkingDirectory $runScratch
    } finally {
        foreach ($name in $oldValues.Keys) {
            $saved = $oldValues[$name]
            if ($saved.present) {
                [System.Environment]::SetEnvironmentVariable($name, [string]$saved.value, 'Process')
            } else {
                Remove-Item -LiteralPath ('Env:' + $name) -ErrorAction SilentlyContinue
            }
        }
    }
    Assert-NativeExit $commit 0 'git commit'
    $oidCall = Invoke-Recorded -Label 'git-rev-parse' -Executable $gitPath -Arguments @('-C', $Path, 'rev-parse', '--verify', 'HEAD^{commit}') -WorkingDirectory $runScratch
    Assert-NativeExit $oidCall 0 'git rev-parse'
    $oid = $oidCall.output.Trim()
    if ($oid -notmatch '^[0-9a-f]{40}$') {
        throw "Fixture commit did not resolve to a full SHA-1 OID: $oid"
    }
    return $oid
}

function Get-CheckReport {
    param([object]$Call)
    try {
        return $Call.output | ConvertFrom-Json -ErrorAction Stop
    } catch {
        return $null
    }
}

function Get-CheckFacts {
    param([object]$Report)
    if ($null -eq $Report) { return $null }
    $findings = @($Report.findings | ForEach-Object { [string]$_.rule_id })
    $runs = @($Report.runs | ForEach-Object {
        [ordered]@{
            tool = $_.tool
            required = $_.required
            status = $_.status
            rules = @($_.rules)
            version = $_.version
            native_exit = $_.native_exit
            reason = $_.reason
        }
    })
    $gates = @($Report.gates | ForEach-Object {
        [ordered]@{
            id = $_.id
            status = $_.status
            exit = $_.exit
            reason_code = $_.reason_code
            output_sha256 = $_.output_sha256
        }
    })
    return [ordered]@{
        verdict = $Report.verdict
        reason = $Report.reason
        finding_ids = $findings
        runs = $runs
        gates = $gates
    }
}

function Add-CheckCase {
    param(
        [string]$Id,
        [object]$Call,
        [object]$BaseOid,
        [object]$HeadOid,
        [int]$ExpectedExit,
        [string]$Oracle,
        [string]$RequiredFinding = '',
        [string]$RequiredRunTool = '',
        [string]$RequiredRunStatus = '',
        [string]$RequiredRunReason = '',
        [string]$RequiredReportReason = '',
        [bool]$RequireNoRuff = $false,
        [string]$RequiredGateStatus = '',
        [string]$RequiredGateReason = '',
        [object]$ScopeOid = $null
    )
    $report = Get-CheckReport $Call
    $facts = Get-CheckFacts $report
    $met = ($null -ne $Call.exit -and [int]$Call.exit -eq $ExpectedExit -and $null -ne $report -and [int]$report.verdict -eq $ExpectedExit)
    if ($RequiredFinding) {
        $met = $met -and (@($facts.finding_ids) -contains $RequiredFinding)
    }
    if ($RequiredRunStatus) {
        $matchingRuns = @($report.runs | Where-Object { $_.tool -eq $RequiredRunTool })
        $met = $met -and (@($matchingRuns | Where-Object { $_.status -eq $RequiredRunStatus }).Count -gt 0)
    }
    if ($RequireNoRuff) {
        $met = $met -and (@($report.runs | Where-Object { $_.tool -eq 'ruff' }).Count -eq 0)
    }
    if ($RequiredRunReason) {
        $matchingRuns = @($report.runs | Where-Object { $_.tool -eq $RequiredRunTool -and $_.reason -ceq $RequiredRunReason })
        $met = $met -and ($matchingRuns.Count -gt 0)
    }
    if ($RequiredReportReason) {
        $met = $met -and ([string]$report.reason -ceq $RequiredReportReason)
    }
    if ($RequiredGateStatus) {
        $matchingGates = @($report.gates | Where-Object { $_.status -eq $RequiredGateStatus })
        $met = $met -and ($matchingGates.Count -gt 0)
        if ($RequiredGateReason) {
            $met = $met -and (@($matchingGates | Where-Object { $_.reason_code -eq $RequiredGateReason }).Count -gt 0)
        }
    }
    Add-Case -Id $Id -Oracle $Oracle -Call $Call -ExpectedExit $ExpectedExit -BaseOid $BaseOid -HeadOid $HeadOid -Facts $facts -ExpectationMet $met -ScopeOid $ScopeOid
    return [pscustomobject]@{ report = $report; facts = $facts; expectation_met = $met }
}

function Build-PilotRepo {
    param([string]$Name, [string]$HeadFixture)
    $path = Initialize-Repo $Name
    Copy-InputFile 'fixtures/SUP-001/base/sample.py' (Join-Path $path 'sample.py')
    $catalog = Invoke-Recorded -Label "$Name-catalog-init" -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $path, '--only', 'SUP-001,SUP-003,CFG-002', '--json') -WorkingDirectory $runScratch
    Assert-NativeExit $catalog 0 'embedded catalog initialization'
    Add-Case -Id "$Name-CATALOG-INIT" -Oracle 'v1 embedded catalog records are vendored without conflict before B' -Call $catalog -ExpectedExit 0 -ExpectationMet ($catalog.exit -eq 0)
    $base = Commit-Repo $path 'fixture base' 0
    Copy-InputFile $HeadFixture (Join-Path $path 'sample.py')
    $head = Commit-Repo $path 'fixture head' 1
    return [pscustomobject]@{ path = $path; base = $base; head = $head }
}

function Build-GoOnlyRepo {
    $path = Initialize-Repo 'go-only'
    Copy-InputFile 'fixtures/baseline-replay/go-only/base/main.go' (Join-Path $path 'main.go')
    $catalog = Invoke-Recorded -Label 'go-only-catalog-init' -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $path, '--only', 'SUP-001,SUP-003,CFG-002', '--json') -WorkingDirectory $runScratch
    Assert-NativeExit $catalog 0 'Go-only embedded catalog initialization'
    Add-Case -Id 'GO-ONLY-CATALOG' -Oracle 'base carries the v1 catalog; the pair changes only Go' -Call $catalog -ExpectedExit 0 -ExpectationMet ($catalog.exit -eq 0)
    $base = Commit-Repo $path 'fixture base' 0
    Copy-InputFile 'fixtures/baseline-replay/go-only/head/main.go' (Join-Path $path 'main.go')
    $head = Commit-Repo $path 'fixture head' 1
    return [pscustomobject]@{ path = $path; base = $base; head = $head }
}

function Build-PreCatalogRepo {
    $path = Initialize-Repo 'pre-catalog'
    Copy-InputFile 'fixtures/baseline-replay/pre-catalog/base/sample.py' (Join-Path $path 'sample.py')
    $base = Commit-Repo $path 'fixture base' 0
    $catalog = Invoke-Recorded -Label 'pre-catalog-head-init' -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $path, '--only', 'SUP-001,SUP-003,CFG-002', '--json') -WorkingDirectory $runScratch
    Assert-NativeExit $catalog 0 'head-only embedded catalog initialization'
    Add-Case -Id 'PRE-CATALOG-HEAD-INIT' -Oracle 'records are introduced at H only; B remains catalog-free' -Call $catalog -ExpectedExit 0 -BaseOid $base -ExpectationMet ($catalog.exit -eq 0)
    Copy-InputFile 'fixtures/baseline-replay/pre-catalog/head/sample.py' (Join-Path $path 'sample.py')
    $head = Commit-Repo $path 'fixture head' 1
    return [pscustomobject]@{ path = $path; base = $base; head = $head }
}

function Build-AuditRepo {
    $path = Initialize-Repo 'audit-undefined'
    Copy-InputFile 'fixtures/baseline-replay/audit-undefined/base/sample.py' (Join-Path $path 'sample.py')
    $catalog = Invoke-Recorded -Label 'audit-catalog-init' -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $path, '--only', 'SUP-001,SUP-003,CFG-002', '--json') -WorkingDirectory $runScratch
    Assert-NativeExit $catalog 0 'audit catalog initialization'
    Add-Case -Id 'AUDIT-CATALOG-INIT' -Oracle 'check bindings exist at B while boundaries and use-case declarations remain absent' -Call $catalog -ExpectedExit 0 -ExpectationMet ($catalog.exit -eq 0)
    $base = Commit-Repo $path 'fixture base' 0
    Copy-InputFile 'fixtures/baseline-replay/audit-undefined/head/sample.py' (Join-Path $path 'sample.py')
    $head = Commit-Repo $path 'fixture head' 1
    return [pscustomobject]@{ path = $path; base = $base; head = $head }
}

function Build-FullCatalogRepo {
    $path = Initialize-Repo 'coverage-full-catalog'
    Copy-InputFile 'fixtures/SUP-001/base/sample.py' (Join-Path $path 'sample.py')
    $catalog = Invoke-Recorded -Label 'coverage-full-catalog-init' -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $path, '--json') -WorkingDirectory $runScratch
    Assert-NativeExit $catalog 0 'full embedded catalog initialization for coverage'
    Add-Case -Id 'COVERAGE-CATALOG-INIT' -Oracle 'coverage baseline B carries every selected v1 embedded rule record and lock' -Call $catalog -ExpectedExit 0 -ExpectationMet ($catalog.exit -eq 0)
    $base = Commit-Repo $path 'fixture base' 0
    Copy-InputFile 'fixtures/SUP-001/red/sample.py' (Join-Path $path 'sample.py')
    $head = Commit-Repo $path 'fixture head' 1
    return [pscustomobject]@{ path = $path; base = $base; head = $head }
}

function Build-GateRepo {
    param([string]$Name, [string[]]$GateArgv)
    $path = Initialize-Repo $Name
    Write-Utf8NoBom (Join-Path $path 'main.go') "package sample`n`nfunc Value() int { return 1 }`n"
    $argvToml = '[' + (($GateArgv | ForEach-Object { '"' + $_ + '"' }) -join ', ') + ']'
    $manifest = "schema = 1`n`n[[gates]]`nid = `"fixture-gate`"`nargv = $argvToml`ntimeout_secs = 5`n"
    Write-Utf8NoBom (Join-Path $path 'gates.toml') $manifest
    $base = Commit-Repo $path 'fixture base' 0
    Write-Utf8NoBom (Join-Path $path 'main.go') "package sample`n`nfunc Value() int { return 2 }`n"
    $head = Commit-Repo $path 'fixture head' 1
    return [pscustomobject]@{ path = $path; base = $base; head = $head }
}

function Restore-ProcessEnvironment {
    param([hashtable]$Saved)
    foreach ($name in $Saved.Keys) {
        [System.Environment]::SetEnvironmentVariable($name, $Saved[$name], 'Process')
    }
}

$binaryPath = Get-FullPath $Binary
$scratchPath = Get-FullPath $Scratch
$outputPath = Get-FullPath $Output
if (-not (Test-Path -LiteralPath $binaryPath -PathType Leaf)) {
    throw "Binary file does not exist: $binaryPath"
}
$script:BinarySha256 = Get-FileSha256 -Path $binaryPath
if (Test-ChildPath $repoRoot $scratchPath -or $scratchPath.Equals($repoRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'Scratch must be outside the checkout.'
}
New-Item -ItemType Directory -Path $scratchPath -Force | Out-Null
New-Item -ItemType Directory -Path $outputPath -Force | Out-Null
$runId = [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ')
$runScratch = Join-Path $scratchPath $runId
$runOutput = Join-Path $outputPath $runId
New-Item -ItemType Directory -Path $runScratch -Force | Out-Null
New-Item -ItemType Directory -Path $runOutput -Force | Out-Null
$emptyHooks = Join-Path $runScratch 'empty-hooks'
New-Item -ItemType Directory -Path $emptyHooks -Force | Out-Null
$emptyGlobalConfig = Join-Path $runScratch 'empty-global.gitconfig'
Write-Utf8NoBom $emptyGlobalConfig ''

$gitCommand = Get-Command git -ErrorAction Stop
$gitPath = $gitCommand.Source
$script:GitPath = $gitPath
$ruffCommand = Get-Command ruff -ErrorAction SilentlyContinue
$ruffPath = if ($null -eq $ruffCommand) { $null } else { $ruffCommand.Source }
$pythonCommand = Get-Command python -ErrorAction SilentlyContinue
$pythonPath = if ($null -eq $pythonCommand) { $null } else { $pythonCommand.Source }
$processEnvNames = @(
    'GIT_CONFIG_GLOBAL', 'GIT_CONFIG_NOSYSTEM', 'GIT_TERMINAL_PROMPT',
    'GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_OBJECT_DIRECTORY',
    'GIT_ALTERNATE_OBJECT_DIRECTORIES', 'GIT_CONFIG_COUNT', 'GIT_CONFIG_KEY_0',
    'GIT_CONFIG_VALUE_0', 'GIT_AUTHOR_NAME', 'GIT_AUTHOR_EMAIL',
    'GIT_COMMITTER_NAME', 'GIT_COMMITTER_EMAIL', 'GIT_AUTHOR_DATE', 'GIT_COMMITTER_DATE'
)
$savedEnvironment = @{}
foreach ($name in $processEnvNames) {
    $savedEnvironment[$name] = [System.Environment]::GetEnvironmentVariable($name, 'Process')
}
$fullPath = $env:PATH
$script:BinaryVersion = $null
$script:GitVersion = $null
$script:RuffVersion = $null
$script:WrongRuffVersion = $null
$script:GitObjectFormat = 'sha1'
$script:RunScratch = $runScratch
$script:RunOutput = $runOutput

try {
    $env:GIT_CONFIG_NOSYSTEM = '1'
    $env:GIT_CONFIG_GLOBAL = $emptyGlobalConfig
    $env:GIT_TERMINAL_PROMPT = '0'

    $versionCall = Invoke-Recorded -Label 'binary-version' -Executable $binaryPath -Arguments @('--version') -WorkingDirectory $repoRoot
    $script:BinaryVersion = $versionCall.output.Trim()
    Add-Case -Id 'BINARY-VERSION' -Oracle 'the selected executable is aw-swe 1.0.4' -Call $versionCall -ExpectedExit 0 -ExpectationMet ($versionCall.exit -eq 0 -and $script:BinaryVersion -eq 'aw-swe 1.0.4')
    if ($versionCall.exit -ne 0 -or $script:BinaryVersion -ne 'aw-swe 1.0.4') {
        throw "Selected binary is not the required 1.0.4 executable: $($script:BinaryVersion)"
    }

    $gitVersionCall = Invoke-Recorded -Label 'git-version' -Executable $gitPath -Arguments @('--version') -WorkingDirectory $runScratch
    $script:GitVersion = $gitVersionCall.output.Trim()
    Assert-NativeExit $gitVersionCall 0 'Git version probe'
    if ($null -ne $ruffPath) {
        $ruffVersionCall = Invoke-Recorded -Label 'ruff-version' -Executable $ruffPath -Arguments @('--version') -WorkingDirectory $runScratch
        $script:RuffVersion = $ruffVersionCall.output.Trim()
        Add-Case -Id 'RUFF-VERSION' -Oracle 'the resolved Ruff executable is at least the v1 lock minimum' -Call $ruffVersionCall -ExpectedExit 0 -ExpectationMet ($ruffVersionCall.exit -eq 0)
    } else {
        Add-Case -Id 'RUFF-VERSION' -Oracle 'a Ruff executable is required for completed pilot runs' -Call $null -ExpectedExit 0 -ExpectationMet $false -Note 'Ruff is absent from the replay process PATH.'
    }
    $doctorRuffPin = '0.11.13'
    $wrongRuffPath = $env:AW_SWE_TEST_WRONG_RUFF
    $wrongRuffVerified = $false
    $wrongRuffReason = 'AW_SWE_TEST_WRONG_RUFF is not set; the doctor replay needs an absolute path to Ruff with a version other than the 0.11.13 fixture pin.'

    if (-not [string]::IsNullOrWhiteSpace($wrongRuffPath)) {
        if (-not [System.IO.Path]::IsPathRooted($wrongRuffPath)) {
            $wrongRuffReason = 'AW_SWE_TEST_WRONG_RUFF must be an absolute path to the alternate Ruff executable.'
        } elseif (-not (Test-Path -LiteralPath $wrongRuffPath -PathType Leaf)) {
            $wrongRuffReason = 'AW_SWE_TEST_WRONG_RUFF does not name an existing executable file.'
        } else {
            $wrongRuffPath = [System.IO.Path]::GetFullPath($wrongRuffPath)
            $wrongRuffVersionCall = Invoke-Recorded -Label 'wrong-ruff-version' -Executable $wrongRuffPath -Arguments @('--version') -WorkingDirectory $runScratch
            $script:WrongRuffVersion = $wrongRuffVersionCall.output.Trim()
            if ($wrongRuffVersionCall.exit -ne 0) {
                $wrongRuffReason = "AW_SWE_TEST_WRONG_RUFF --version failed with exit $($wrongRuffVersionCall.exit)."
            } elseif ($script:WrongRuffVersion -notmatch '^ruff (?<version>\d+\.\d+\.\d+)$') {
                $wrongRuffReason = 'AW_SWE_TEST_WRONG_RUFF did not report a recognizable Ruff version.'
            } elseif ($Matches.version -eq $doctorRuffPin) {
                $wrongRuffReason = "AW_SWE_TEST_WRONG_RUFF reports the fixture pin ruff $doctorRuffPin, so it is not a wrong-pin control."
            } else {
                $script:WrongRuffSha256 = Get-FileSha256 -Path $wrongRuffPath
                $wrongRuffVerified = $true
                $wrongRuffReason = $null
            }
        }

        $wrongRuffFacts = [ordered]@{
            pinned_version = $doctorRuffPin
            path = $wrongRuffPath
            version = $script:WrongRuffVersion
            sha256 = $script:WrongRuffSha256
        }
        Add-Case -Id 'WRONG-RUFF-VERSION' -Oracle 'the optional CFG-002 doctor prerequisite is an absolute Ruff executable with a verified version different from the fixture pin 0.11.13' -Call $wrongRuffVersionCall -ExpectedExit 0 -Facts $wrongRuffFacts -ExpectationMet $wrongRuffVerified -Note $wrongRuffReason
    }

    $pilotGreen = Build-PilotRepo 'pilot-green' 'fixtures/SUP-001/green/sample.py'
    $pilotRed = Build-PilotRepo 'pilot-red' 'fixtures/SUP-001/red/sample.py'
    $goOnly = Build-GoOnlyRepo
    $preCatalog = Build-PreCatalogRepo
    $auditRepo = Build-AuditRepo

    $greenCall = Invoke-Recorded -Label 'check-green' -Executable $binaryPath -Arguments @('check', '--changed', $pilotGreen.base, '--head', $pilotGreen.head, '--json') -WorkingDirectory $pilotGreen.path
    Add-CheckCase -Id 'CHK-PY-GREEN' -Call $greenCall -BaseOid $pilotGreen.base -HeadOid $pilotGreen.head -ExpectedExit 0 -Oracle 'green SUP-001 check exits 0 and the required native Ruff run completes' -RequiredRunTool 'ruff' -RequiredRunStatus 'completed' | Out-Null

    $redCall = Invoke-Recorded -Label 'check-red' -Executable $binaryPath -Arguments @('check', '--changed', $pilotRed.base, '--head', $pilotRed.head, '--json') -WorkingDirectory $pilotRed.path
    Add-CheckCase -Id 'CHK-PY-RED' -Call $redCall -BaseOid $pilotRed.base -HeadOid $pilotRed.head -ExpectedExit 1 -Oracle 'red SUP-001 check exits 1, includes SUP-001, and completes native Ruff' -RequiredFinding 'SUP-001' -RequiredRunTool 'ruff' -RequiredRunStatus 'completed' | Out-Null

    if ($null -ne $ruffPath) {
        $ruffDirect = Invoke-Recorded -Label 'ruff-red-direct' -Executable $ruffPath -Arguments @('check', '--select', 'F401,RUF100', '--output-format', 'json', 'sample.py') -WorkingDirectory $pilotRed.path
        $ruffResult = Get-RuffDirectResult -Output $ruffDirect.output -Exit $ruffDirect.exit
        Add-Case -Id 'RUFF-RED-DIRECT' -Oracle 'run native Ruff with F401,RUF100 on the same red SUP-001 input; preserve its actual diagnostic and exit' -Call $ruffDirect -ExpectedExit $null -BaseOid $pilotRed.base -HeadOid $pilotRed.head -Facts ([ordered]@{ version = $script:RuffVersion; parsed_findings = $ruffResult.parsed_findings; run_completed = $ruffResult.run_completed }) -ExpectationMet $ruffResult.run_completed
    } else {
        Add-Case -Id 'RUFF-RED-DIRECT' -Oracle 'native Ruff comparison on the red input requires the resolved Ruff executable' -Call $null -ExpectedExit $null -BaseOid $pilotRed.base -HeadOid $pilotRed.head -ExpectationMet $false -Note 'Ruff is absent from PATH; the native comparison was not substituted.'
    }

    $gitDirectory = Split-Path -Parent $gitPath
    $systemDirectory = Join-Path $env:SystemRoot 'System32'
    $env:PATH = @($gitDirectory, $systemDirectory) -join [System.IO.Path]::PathSeparator
    $missingRuffCall = Invoke-Recorded -Label 'check-without-ruff' -Executable $binaryPath -Arguments @('check', '--changed', $pilotRed.base, '--head', $pilotRed.head, '--json') -WorkingDirectory $pilotRed.path
    $env:PATH = $fullPath
    Add-CheckCase -Id 'CHK-PY-NORUFF' -Call $missingRuffCall -BaseOid $pilotRed.base -HeadOid $pilotRed.head -ExpectedExit 2 -Oracle 'the same red pilot pair exits 2, retains SUP-001, and reports the exact missing-Ruff reason' -RequiredFinding 'SUP-001' -RequiredRunTool 'ruff' -RequiredRunStatus 'missing_tool' -RequiredRunReason 'Ruff >= 0.11.13 not found on PATH (ruff.exe); install it' | Out-Null

    $plainGoCall = Invoke-Recorded -Label 'check-go-plain' -Executable $binaryPath -Arguments @('check', '--changed', $goOnly.base, '--head', $goOnly.head, '--json') -WorkingDirectory $goOnly.path
    Add-CheckCase -Id 'CHK-PLAIN-NOPYTHON' -Call $plainGoCall -BaseOid $goOnly.base -HeadOid $goOnly.head -ExpectedExit 2 -Oracle 'plain Go-only check remains incomplete under v1; it is not changed to pass or not-applicable' -RequiredReportReason 'no changed Python files to check' | Out-Null

    $protectedGoCall = Invoke-Recorded -Label 'check-go-protected' -Executable $binaryPath -Arguments @('check', '--changed', $goOnly.base, '--head', $goOnly.head, '--protected-inputs', '--json') -WorkingDirectory $goOnly.path
    Add-CheckCase -Id 'CHK-PROTECTED-NOPYTHON' -Call $protectedGoCall -BaseOid $goOnly.base -HeadOid $goOnly.head -ExpectedExit 0 -Oracle 'protected Go-only check exits 0 without a Ruff run; this is not Go coverage' -RequireNoRuff $true | Out-Null

    $preCatalogCall = Invoke-Recorded -Label 'check-pre-catalog' -Executable $binaryPath -Arguments @('check', '--changed', $preCatalog.base, '--head', $preCatalog.head, '--protected-inputs', '--json') -WorkingDirectory $preCatalog.path
    $preCatalogReason = "cannot load the effective bindings at base $($preCatalog.base): rules/SUP-001.toml: missing at base $($preCatalog.base)"
    Add-CheckCase -Id 'CHK-PROTECTED-PRECATALOG' -Call $preCatalogCall -BaseOid $preCatalog.base -HeadOid $preCatalog.head -ExpectedExit 2 -Oracle 'protected Python pair exits 2 because rules/SUP-001.toml is missing at B, even though H contains records' -RequiredReportReason $preCatalogReason | Out-Null

    $auditBeforeCall = Invoke-Recorded -Label 'audit-check-before' -Executable $binaryPath -Arguments @('check', '--changed', $auditRepo.base, '--head', $auditRepo.head, '--json') -WorkingDirectory $auditRepo.path
    $auditBefore = Get-CheckReport $auditBeforeCall
    $auditCall = Invoke-Recorded -Label 'audit-undefined' -Executable $binaryPath -Arguments @('audit', '--metrics', '--changed', $auditRepo.base, '--head', $auditRepo.head, '--json') -WorkingDirectory $auditRepo.path
    $auditReport = $null
    try { $auditReport = $auditCall.output | ConvertFrom-Json -ErrorAction Stop } catch { }
    $auditAfterCall = Invoke-Recorded -Label 'audit-check-after' -Executable $binaryPath -Arguments @('check', '--changed', $auditRepo.base, '--head', $auditRepo.head, '--json') -WorkingDirectory $auditRepo.path
    $auditAfter = Get-CheckReport $auditAfterCall
    $auditFacts = $null
    $auditMet = $false
    if ($null -ne $auditReport) {
        $auditFacts = [ordered]@{
            report_only = $auditReport.report_only
            coupling = @($auditReport.coupling | ForEach-Object { [ordered]@{ graph = $_.graph; state = $_.state; reason = $_.reason } })
            change_surface = [ordered]@{ state = $auditReport.change_surface.state; reason = $auditReport.change_surface.reason }
            check_before_verdict = if ($null -eq $auditBefore) { $null } else { $auditBefore.verdict }
            check_after_verdict = if ($null -eq $auditAfter) { $null } else { $auditAfter.verdict }
            check_before_exit = $auditBeforeCall.exit
            check_after_exit = $auditAfterCall.exit
        }
        $undefinedCoupling = @($auditReport.coupling | Where-Object { $_.state -eq 'undefined' -and $_.reason })
        $auditMet = ($auditCall.exit -eq 0 -and $auditReport.report_only -eq $true -and $auditReport.change_surface.state -eq 'undefined' -and $auditReport.change_surface.reason -and $undefinedCoupling.Count -eq 2 -and $auditBeforeCall.exit -eq $auditAfterCall.exit -and $null -ne $auditBefore -and $null -ne $auditAfter -and $auditBefore.verdict -eq $auditAfter.verdict)
    }
    Add-Case -Id 'AUDIT-UNDEFINED' -Oracle 'audit exits 0 with undefined metrics and reasons; check before/after retains identical verdict on the same full B/H pair' -Call $auditCall -ExpectedExit 0 -BaseOid $auditRepo.base -HeadOid $auditRepo.head -Facts $auditFacts -ExpectationMet $auditMet -FixtureRepoPath $auditRepo.path
    Add-Case -Id 'AUDIT-CHECK-BEFORE' -Oracle 'record check outcome before report-only audit' -Call $auditBeforeCall -ExpectedExit $null -BaseOid $auditRepo.base -HeadOid $auditRepo.head -Facts (Get-CheckFacts $auditBefore) -ExpectationMet ($null -ne $auditBefore) -FixtureRepoPath $auditRepo.path
    Add-Case -Id 'AUDIT-CHECK-AFTER' -Oracle 'record check outcome after report-only audit and compare with the before outcome' -Call $auditAfterCall -ExpectedExit $null -BaseOid $auditRepo.base -HeadOid $auditRepo.head -Facts (Get-CheckFacts $auditAfter) -ExpectationMet ($null -ne $auditAfter) -FixtureRepoPath $auditRepo.path

    $scopePath = Initialize-Repo 'scope-fixture'
    Write-Utf8NoBom (Join-Path $scopePath 'plan.md') "# Replay fixture`n`n## Replay boundary`nKeep changes under app.`n"
    Write-Utf8NoBom (Join-Path $scopePath 'app/main.txt') "base`n"
    Write-Utf8NoBom (Join-Path $scopePath '.swe/scope/.keep') ''
    Write-Utf8NoBom (Join-Path $scopePath 'vendor/.keep') ''
    $scopeBase = Commit-Repo $scopePath 'fixture base' 0
    $scopeInit = Invoke-Recorded -Label 'scope-init' -Executable $binaryPath -Arguments @('scope', 'init', '--task', 'replay-scope', '--base', $scopeBase, '--plan', 'plan.md', '--section', '## Replay boundary', '--allow', 'app/**', '--allow', '.swe/scope/**', '--forbid', 'vendor/**') -WorkingDirectory $scopePath
    Add-Case -Id 'SCOPE-INIT' -Oracle 'scope init creates a valid disposable scope manifest and exits 0' -Call $scopeInit -ExpectedExit 0 -BaseOid $scopeBase -ExpectationMet ($scopeInit.exit -eq 0)
    Assert-NativeExit $scopeInit 0 'scope init'
    $scopeApproved = Commit-Repo $scopePath 'fixture scope' 1
    Write-Utf8NoBom (Join-Path $scopePath 'app/main.txt') "head`n"
    $scopeHead = Commit-Repo $scopePath 'fixture head' 2
    $scopeCheck = Invoke-Recorded -Label 'scope-check' -Executable $binaryPath -Arguments @('scope', 'check', '--task', 'replay-scope', '--scope-ref', $scopeApproved, '--head', $scopeHead, '--json') -WorkingDirectory $scopePath
    Add-CheckCase -Id 'SCOPE-CHECK' -Call $scopeCheck -BaseOid $scopeBase -HeadOid $scopeHead -ExpectedExit 0 -Oracle 'scope check reads the manifest from the approved S commit and accepts the in-scope H change' -ScopeOid $scopeApproved | Out-Null

    $contextPath = Join-Path $runOutput 'receipt-context.json'
    $receiptPath = Join-Path $runOutput 'candidate-receipt.json'
    $context = [ordered]@{
        version = 'aw-swe-receipt-context-v1'
        work_id = 'fixture-work'
        attempt_id = 'candidate'
        repo_id = 'fixture/local'
        base_oid = $scopeBase
        target_ref = 'main'
        expected_head_oid = $scopeHead
        scope = [ordered]@{ task = 'replay-scope'; oid = $scopeApproved }
        view = 'worktree'
    }
    Write-Utf8NoBom $contextPath (($context | ConvertTo-Json -Depth 8) + [Environment]::NewLine)
    $capture = Invoke-Recorded -Label 'receipt-capture-worktree' -Executable $binaryPath -Arguments @('receipt', 'capture', '--context', $contextPath, '--view', 'worktree') -WorkingDirectory $scopePath
    if ($capture.exit -eq 0) { Write-Utf8NoBom $receiptPath ($capture.output.TrimEnd() + [Environment]::NewLine) }
    Add-Case -Id 'RECEIPT-CAPTURE-WORKTREE' -Oracle 'capture a worktree receipt against a caller-supplied fixture context and approved scope ref' -Call $capture -ExpectedExit 0 -BaseOid $scopeBase -HeadOid $scopeHead -ExpectationMet ($capture.exit -eq 0 -and (Test-Path -LiteralPath $receiptPath -PathType Leaf)) -ScopeOid $scopeApproved
    if ($capture.exit -eq 0 -and (Test-Path -LiteralPath $receiptPath -PathType Leaf)) {
        $verify = Invoke-Recorded -Label 'receipt-verify-candidate' -Executable $binaryPath -Arguments @('receipt', 'verify', '--context', $contextPath, '--receipt', $receiptPath, '--phase', 'candidate') -WorkingDirectory $scopePath
        Add-Case -Id 'RECEIPT-VERIFY-CANDIDATE' -Oracle 'candidate verification matches the same locally generated receipt and fixture context' -Call $verify -ExpectedExit 0 -BaseOid $scopeBase -HeadOid $scopeHead -ExpectationMet ($verify.exit -eq 0) -ScopeOid $scopeApproved
    } else {
        Add-Case -Id 'RECEIPT-VERIFY-CANDIDATE' -Oracle 'candidate verification requires a successful capture and exact receipt bytes' -Call $null -ExpectedExit 0 -BaseOid $scopeBase -HeadOid $scopeHead -ExpectationMet $false -Note 'Capture did not produce a receipt; verification was not substituted.' -ScopeOid $scopeApproved
    }
    $seam = Invoke-Recorded -Label 'scope-seam-derive' -Executable $binaryPath -Arguments @('scope', 'seam', 'derive', '--uc', 'sample-flow', '--from', "$scopeBase..$scopeHead") -WorkingDirectory $scopePath
    Add-Case -Id 'SCOPE-SEAM-DERIVE' -Oracle 'seam derive creates a draft from the real full-OID B..H range; it grants no approval' -Call $seam -ExpectedExit 0 -BaseOid $scopeBase -HeadOid $scopeHead -ExpectationMet ($seam.exit -eq 0)
    Add-Case -Id 'RECEIPT-VERIFY-REVIEW' -Oracle 'review phase requires an independently assigned reviewer record and review evidence' -Call $null -ExpectedExit $null -ExpectationMet $null -Note 'Not run: no reviewer disposition or review-phase authorization is assigned to this worker.'
    Add-Case -Id 'RECEIPT-VERIFY-PRE-CHECKPOINT' -Oracle 'pre-checkpoint phase requires an operator expectation and staged checkpoint view' -Call $null -ExpectedExit $null -ExpectationMet $null -Note 'Not run: no operator assignment or checkpoint staging exists.'
    Add-Case -Id 'RECEIPT-VERIFY-POST-CHECKPOINT' -Oracle 'post-checkpoint phase requires an operator commit chain and bound protected report' -Call $null -ExpectedExit $null -ExpectationMet $null -Note 'Not run: no checkpoint is assigned; worker cannot manufacture operator authority or commits.'

    $catalogCleanPath = Join-Path $runScratch 'catalog-clean'
    New-Item -ItemType Directory -Path $catalogCleanPath -Force | Out-Null
    $catalogClean = Invoke-Recorded -Label 'catalog-init-clean' -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $catalogCleanPath, '--only', 'SUP-001', '--json') -WorkingDirectory $runScratch
    Add-Case -Id 'CATALOG-INIT-CLEAN' -Oracle 'catalog init writes the selected embedded record and lock without conflict' -Call $catalogClean -ExpectedExit 0 -ExpectationMet ($catalogClean.exit -eq 0)

    $catalogConflictPath = Join-Path $runScratch 'catalog-conflict'
    New-Item -ItemType Directory -Path (Join-Path $catalogConflictPath 'rules') -Force | Out-Null
    Write-Utf8NoBom (Join-Path $catalogConflictPath 'rules/SUP-001.toml') "id = `"SUP-001`"`nversion = 0`n"
    $catalogConflict = Invoke-Recorded -Label 'catalog-init-conflict' -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $catalogConflictPath, '--only', 'SUP-001', '--json') -WorkingDirectory $runScratch
    Add-Case -Id 'CATALOG-INIT-CONFLICT' -Oracle 'catalog init reports the differing selected record and exits 1 without forcing it' -Call $catalogConflict -ExpectedExit 1 -ExpectationMet ($catalogConflict.exit -eq 1)

    $catalogMissingPath = Join-Path $runScratch 'catalog-missing-root'
    $catalogGap = Invoke-Recorded -Label 'catalog-init-gap' -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $catalogMissingPath, '--only', 'SUP-001', '--json') -WorkingDirectory $runScratch
    Add-Case -Id 'CATALOG-INIT-GAP' -Oracle 'catalog init reports an absent root as incomplete and exits 2' -Call $catalogGap -ExpectedExit 2 -ExpectationMet ($catalogGap.exit -eq 2)

    $doctorRoot = Join-Path $runScratch 'doctor-catalog'
    New-Item -ItemType Directory -Path $doctorRoot -Force | Out-Null
    $doctorCatalogInit = Invoke-Recorded -Label 'doctor-catalog-init' -Executable $binaryPath -Arguments @('catalog', 'init', '--root', $doctorRoot, '--json') -WorkingDirectory $runScratch
    Assert-NativeExit $doctorCatalogInit 0 'doctor catalog initialization'
    Copy-InputTree 'fixtures' (Join-Path $doctorRoot 'fixtures')
    $doctorReplay = Invoke-Recorded -Label 'doctor-replay' -Executable $binaryPath -Arguments @('doctor', '--catalog', $doctorRoot, '--json') -WorkingDirectory $runScratch
    $doctorJson = $null
    try { $doctorJson = $doctorReplay.output | ConvertFrom-Json -ErrorAction Stop } catch { }
    $doctorReplays = if ($null -eq $doctorJson) { @() } else { @($doctorJson.replays | ForEach-Object { [ordered]@{ rule_id = $_.rule_id; verifier = $_.verifier; red_complete = $_.red_complete; red_fired = $_.red_fired; green_complete = $_.green_complete; green_fired = $_.green_fired } }) }
    $doctorRuffFacts = [ordered]@{ pinned_version = $doctorRuffPin; path = $wrongRuffPath; version = $script:WrongRuffVersion; sha256 = $script:WrongRuffSha256 }
    if ($wrongRuffVerified) {
        $doctorFacts = [ordered]@{ measurement_status = 'measured'; exit_code = $doctorJson.exit_code; diagnostics = @($doctorJson.diagnostics); replays = $doctorReplays; wrong_ruff = $doctorRuffFacts }
        Add-Case -Id 'DOCTOR-REPLAY' -Oracle 'doctor replays the full embedded v1 catalog against copied local fixtures; 0 clean, 1 catalog finding, 2 incomplete' -Call $doctorReplay -ExpectedExit 0 -Facts $doctorFacts -ExpectationMet ($doctorReplay.exit -eq 0 -and $null -ne $doctorJson -and $doctorJson.exit_code -eq 0)
    } else {
        $doctorReportExit = if ($null -eq $doctorJson) { $null } else { $doctorJson.exit_code }
        $doctorDiagnostics = if ($null -eq $doctorJson) { @() } else { @($doctorJson.diagnostics) }
        $doctorFacts = [ordered]@{ measurement_status = 'unmeasured'; reason = $wrongRuffReason; exit_code = $doctorReportExit; diagnostics = $doctorDiagnostics; replays = $doctorReplays; wrong_ruff = $doctorRuffFacts }
        Add-Case -Id 'DOCTOR-REPLAY' -Oracle 'doctor replay measurement requires a verified Ruff executable different from the fixture pin 0.11.13; an unqualified replay is not counted as measured' -Call $doctorReplay -ExpectedExit $null -Facts $doctorFacts -ExpectationMet $null -Note $wrongRuffReason
    }

    $coverageRepo = Build-FullCatalogRepo
    $coverageCall = Invoke-Recorded -Label 'doctor-coverage' -Executable $binaryPath -Arguments @('doctor', '--coverage', '--changed', $coverageRepo.base, '--head', $coverageRepo.head, '--json') -WorkingDirectory $coverageRepo.path
    $coverageJson = $null
    try { $coverageJson = $coverageCall.output | ConvertFrom-Json -ErrorAction Stop } catch { }
    $coverageFacts = if ($null -eq $coverageJson) { $null } else { [ordered]@{ exit_code = $coverageJson.exit_code; rows = @($coverageJson.rows); diagnostics = @($coverageJson.diagnostics) } }
    $coverageExpected = $null
    $coverageMet = $null
    $coverageNote = 'No declared language-floor axis produced a row; preserve the observed exit but do not claim coverage.'
    if ($null -ne $coverageJson) {
        $coverageRows = @($coverageJson.rows)
        $hasGapRow = @($coverageRows | Where-Object { $_.status -eq 'gap' }).Count -gt 0
        $hasLintError = @($coverageJson.diagnostics | Where-Object { $_.severity -eq 'error' }).Count -gt 0
        $coverageExpected = if ($hasGapRow -or $null -eq $coverageJson.base -or $null -eq $coverageJson.head) { 2 } elseif ($hasLintError) { 1 } else { 0 }
        if ($coverageRows.Count -gt 0) {
            $coverageMet = ($coverageCall.exit -eq $coverageExpected -and $coverageJson.exit_code -eq $coverageExpected)
            $coverageNote = 'At least one declared floor axis was measured; compare each row status, requested/covered targets, and gaps.'
        }
    }
    Add-Case -Id 'DOCTOR-COVERAGE' -Oracle 'coverage exit 0 means every declared axis is covered; 1 catalog lint error; 2 axis gap or incomplete session. Empty rows are not a coverage claim.' -Call $coverageCall -ExpectedExit $coverageExpected -BaseOid $coverageRepo.base -HeadOid $coverageRepo.head -Facts $coverageFacts -ExpectationMet $coverageMet -Note $coverageNote

    $pluginPath = Join-Path $runScratch 'acme-tools'
    Copy-InputTree 'plugins/acme-tools' $pluginPath
    $pluginHome = Join-Path $runScratch 'plugin-home'
    $pluginPathEntries = @((Split-Path -Parent $pythonPath), $systemDirectory)
    $sentinelName = 'AW_SWE_REPLAY_SENTINEL'
    $sentinelValue = 'ghp_NOT_A_REAL_CREDENTIAL_SENTINEL_0000000000000000'
    $sentinelBytes = [System.Text.Encoding]::UTF8.GetBytes($sentinelValue)
    $sentinelHasher = [System.Security.Cryptography.SHA256]::Create()
    try {
        $sentinelSha = [BitConverter]::ToString($sentinelHasher.ComputeHash($sentinelBytes)).Replace('-', '').ToLowerInvariant()
    } finally {
        $sentinelHasher.Dispose()
    }
    $oldSentinel = [System.Environment]::GetEnvironmentVariable($sentinelName, 'Process')
    try {
        [System.Environment]::SetEnvironmentVariable($sentinelName, $sentinelValue, 'Process')
        $pluginCall = Invoke-WithAllowlistedProcessEnvironment -Label 'plugin-test' -Executable $binaryPath -Arguments @('plugin', 'test', $pluginPath) -WorkingDirectory $runScratch -Profile 'plugin-parent-clear-home-scratch-path-python-system32' -PathEntries $pluginPathEntries -HomePath $pluginHome -EnablePython
        Add-Case -Id 'PLUGIN-LOCAL-001-003' -Oracle 'run the trusted stdlib-only acme plugin with the parent environment cleared to a scratch HOME and minimal Python/System32 PATH' -Call $pluginCall -ExpectedExit 0 -ExpectationMet ($pluginCall.exit -eq 0) -Facts ([ordered]@{ sentinel_name = $sentinelName; parent_sentinel_sha256 = $sentinelSha; parent_sentinel_present = $true; child_sentinel_observed = $null; os_network_isolation = $false }) -Note 'The host has no OS-level network isolation; only the trusted local sample, inspected as no-network/no-credential code, is run.'
        $probePath = Join-Path $runScratch 'template-sentinel-probe'
        Copy-InputTree 'plugins/acme-tools/template-v1' $probePath
        $probeCodePath = Join-Path $probePath 'checks.py'
        $probeCode = [System.IO.File]::ReadAllText($probeCodePath).Replace("`r`n", "`n")
        $probeCode = $probeCode.Replace("import json`n", "import json`nimport os`n")
        $probeCode = $probeCode.Replace("def main():`n", "def main():`n    if os.environ.get('$sentinelName'):`n        raise SystemExit(73)`n")
        Write-Utf8NoBom $probeCodePath $probeCode
        $probeCall = Invoke-WithAllowlistedProcessEnvironment -Label 'plugin-env-sentinel' -Executable $binaryPath -Arguments @('plugin', 'test', $probePath) -WorkingDirectory $runScratch -Profile 'plugin-sentinel-probe-parent-clear-home-scratch-path-python-system32' -PathEntries $pluginPathEntries -HomePath $pluginHome -EnablePython
        $sentinelAbsent = ($probeCall.exit -eq 0)
        $probeFacts = [ordered]@{ sentinel_name = $sentinelName; parent_sentinel_sha256 = $sentinelSha; parent_sentinel_present = $true; child_sentinel_observed = if ($sentinelAbsent) { $false } else { $null }; child_probe_exit = $probeCall.exit; os_network_isolation = $false }
        Add-Case -Id 'PLUGIN-ENV-SENTINEL' -Oracle 'template child exits 73 if the parent sentinel reaches it; plugin-test exit 0 proves the sentinel was absent in child' -Call $probeCall -ExpectedExit 0 -Facts $probeFacts -ExpectationMet $sentinelAbsent -Note 'Fake credential-like value is never written to the ledger; no OS-level network isolation is claimed.'
        $script:SentinelEvidence = $probeFacts
    } finally {
        [System.Environment]::SetEnvironmentVariable($sentinelName, $oldSentinel, 'Process')
    }

    if ($null -ne $pythonPath) {
        $skillsHome = Join-Path $runScratch 'skills-home'
        New-Item -ItemType Directory -Path $skillsHome -Force | Out-Null
        $savedHome = @{
            HOME = $env:HOME
            USERPROFILE = $env:USERPROFILE
            APPDATA = $env:APPDATA
            LOCALAPPDATA = $env:LOCALAPPDATA
        }
        try {
            $env:HOME = $skillsHome
            $env:USERPROFILE = $skillsHome
            $env:APPDATA = Join-Path $skillsHome 'AppData/Roaming'
            $env:LOCALAPPDATA = Join-Path $skillsHome 'AppData/Local'
            $skillsInstall = Invoke-Recorded -Label 'skills-install' -Executable $binaryPath -Arguments @('skills', 'install') -WorkingDirectory $runScratch
            Add-Case -Id 'SKILLS-INSTALL' -Oracle 'install the binary-embedded bundle into an isolated temporary home and exit 0' -Call $skillsInstall -ExpectedExit 0 -ExpectationMet ($skillsInstall.exit -eq 0)
            $skillsStatus = Invoke-Recorded -Label 'skills-status' -Executable $binaryPath -Arguments @('skills', 'status') -WorkingDirectory $runScratch
            Add-Case -Id 'SKILLS-STATUS' -Oracle 'status reports the just-installed isolated marker inventory clean with exit 0' -Call $skillsStatus -ExpectedExit 0 -ExpectationMet ($skillsStatus.exit -eq 0)
        } finally {
            Restore-ProcessEnvironment $savedHome
        }
    } else {
        Add-Case -Id 'SKILLS-INSTALL' -Oracle 'skills install must be tested under an isolated home' -Call $null -ExpectedExit 0 -ExpectationMet $false -Note 'Python was not found; the home-isolated install/status lane was not run.'
        Add-Case -Id 'SKILLS-STATUS' -Oracle 'skills status measures only the isolated install marker' -Call $null -ExpectedExit 0 -ExpectationMet $false -Note 'No isolated install marker was produced.'
    }

    $gateHome = Join-Path $runScratch 'gate-home'
    $gatePathEntries = @($gitDirectory, $systemDirectory)
    $script:GateProfile = [ordered]@{ path = $gatePathEntries; home = $gateHome; environment = 'clear then SystemRoot/WINDIR/COMSPEC/PATHEXT/PATH/HOME/USERPROFILE/APPDATA/LOCALAPPDATA/TEMP/TMP/GIT_CONFIG_* only'; os_network_isolation = $false; child_policy = 'v1 gate runner env_clear; fixture argv is cmd.exe exit only' }
    $gatePass = Build-GateRepo 'gate-pass' @('cmd.exe', '/d', '/c', 'exit 0')
    $gatePassCall = Invoke-WithAllowlistedProcessEnvironment -Label 'check-gate-pass' -Executable $binaryPath -Arguments @('check', '--changed', $gatePass.base, '--head', $gatePass.head, '--protected-inputs', '--gates', '--json') -WorkingDirectory $gatePass.path -Profile 'gate-parent-clear-home-scratch-path-git-system32' -PathEntries $gatePathEntries -HomePath $gateHome
    Add-CheckCase -Id 'CHK-GATE-PASS' -Call $gatePassCall -BaseOid $gatePass.base -HeadOid $gatePass.head -ExpectedExit 0 -Oracle 'protected check with the local cmd.exe exit gate passes; gate child env_clear is enforced by v1' -RequiredGateStatus 'pass' | Out-Null

    $gateFail = Build-GateRepo 'gate-fail' @('cmd.exe', '/d', '/c', 'exit 1')
    $gateFailCall = Invoke-WithAllowlistedProcessEnvironment -Label 'check-gate-fail' -Executable $binaryPath -Arguments @('check', '--changed', $gateFail.base, '--head', $gateFail.head, '--protected-inputs', '--gates', '--json') -WorkingDirectory $gateFail.path -Profile 'gate-parent-clear-home-scratch-path-git-system32' -PathEntries $gatePathEntries -HomePath $gateHome
    Add-CheckCase -Id 'CHK-GATE-FAIL' -Call $gateFailCall -BaseOid $gateFail.base -HeadOid $gateFail.head -ExpectedExit 1 -Oracle 'protected check records a declared gate exit 1 as failed and check exit 1' -RequiredGateStatus 'failed' -RequiredGateReason 'exit_failed' | Out-Null

    $gateMissing = Build-GateRepo 'gate-incomplete' @('missing-fixture-program')
    $gateIncompleteCall = Invoke-WithAllowlistedProcessEnvironment -Label 'check-gate-incomplete' -Executable $binaryPath -Arguments @('check', '--changed', $gateMissing.base, '--head', $gateMissing.head, '--protected-inputs', '--gates', '--json') -WorkingDirectory $gateMissing.path -Profile 'gate-parent-clear-home-scratch-path-git-system32' -PathEntries $gatePathEntries -HomePath $gateHome
    Add-CheckCase -Id 'CHK-GATE-INCOMPLETE' -Call $gateIncompleteCall -BaseOid $gateMissing.base -HeadOid $gateMissing.head -ExpectedExit 2 -Oracle 'protected check reports the missing gate binary as incomplete and exits 2' -RequiredGateStatus 'incomplete' -RequiredGateReason 'missing_binary' | Out-Null

} catch {
    $script:SetupError = $_.Exception.Message + ' ' + $_.ScriptStackTrace
} finally {
    $env:PATH = $fullPath
    Restore-ProcessEnvironment $savedEnvironment
}

$ledger = [ordered]@{
    schema = 'aw-swe-replay-ledger-v1'
    run_id = $runId
    binary = [ordered]@{ path = $binaryPath; version = $script:BinaryVersion; sha256 = $script:BinarySha256; package_sha256 = $null; package_source = 'owner PATH executable; release ZIP not supplied to this task' }
    git = [ordered]@{ path = $gitPath; version = $script:GitVersion; object_format = $script:GitObjectFormat }
    ruff = [ordered]@{ path = $ruffPath; version = $script:RuffVersion }
    wrong_ruff = [ordered]@{ pinned_version = $doctorRuffPin; path = $wrongRuffPath; version = $script:WrongRuffVersion; sha256 = $script:WrongRuffSha256 }
    python = [ordered]@{ path = $pythonPath }
    commit_identity = [ordered]@{ name = 'Baseline Fixture'; email = 'fixture@example.invalid'; base_date = '2001-01-01T00:00:00Z'; first_head_date = '2001-01-01T00:00:01Z'; later_date = '2001-01-01T00:00:02Z' }
    scratch = $runScratch
    output = $runOutput
    process_profiles = [ordered]@{
        plugin = [ordered]@{ path = $pluginPathEntries; home = $pluginHome; environment = 'allowlist only; sentinel excluded'; os_network_isolation = $false }
        gates = $script:GateProfile
    }
    sentinel_evidence = $script:SentinelEvidence
    setup_error = $script:SetupError
    commands = $script:Calls.ToArray()
    cases = $script:Cases.ToArray()
}
$ledgerPath = Join-Path $runOutput 'replay-ledger.json'
Write-Utf8NoBom $ledgerPath (($ledger | ConvertTo-Json -Depth 30) + [Environment]::NewLine)
Write-Output "LEDGER=$ledgerPath"
Write-Output "BINARY=$binaryPath VERSION=$script:BinaryVersion"
Write-Output "CASES=$($script:Cases.Count) COMMANDS=$($script:Calls.Count)"
$doctorCase = @($script:Cases | Where-Object { $_.id -eq 'DOCTOR-REPLAY' } | Select-Object -Last 1)
if ($doctorCase.Count -gt 0) {
    Write-Output (Format-DoctorCaseSummary -Case $doctorCase[0] -LedgerPath $ledgerPath)
}
if ($script:SetupError) {
    Write-Error $script:SetupError
    exit 2
}
$unexpected = @($script:Cases | Where-Object { $null -ne $_.expectation_met -and $_.expectation_met -eq $false })
if ($unexpected.Count -gt 0) {
    Write-Error ("Observed outcomes did not match {0} case oracle(s); see the ledger." -f $unexpected.Count)
    exit 1
}
exit 0
