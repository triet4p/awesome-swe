# Opt-in reuse/join matrix runner. Dot-sourced by replay.ps1 only when
# -VerificationState is present; M3 cases, Invoke-ColdReference and
# Compare-CaseExpectation stay unchanged.
. (Join-Path $PSScriptRoot 'replay-verification-barrier.ps1')

function ConvertFrom-VerificationReport {
    param([Parameter(Mandatory = $true)][string]$JsonText)
    $data = $JsonText | ConvertFrom-Json
    $base = ConvertFrom-PlanReport -JsonText $JsonText
    $actual = $null
    if ($null -ne $data.actual) {
        $executed = @($data.actual.executed | ForEach-Object {
            [ordered]@{ action_id = [string]$_.action_id; status = [string]$_.status; coverage = [string]$_.coverage
                tool = [string]$_.tool; tool_version = [string]$_.tool_version; selection = [string]$_.selection
                stage = [string]$_.stage; targets = @($_.targets | ForEach-Object { [string]$_ }); reason = [string]$_.reason }
        })
        $findings = @($data.actual.findings | ForEach-Object {
            "$($_.rule_id)|$($_.severity)|$($_.path)|$($_.reason_code)"
        } | Sort-Object -Unique)
        $provenance = @($data.actual.provenance | ForEach-Object {
            [ordered]@{ action_id = [string]$_.action_id; tool = [string]$_.tool; origin = [string]$_.origin
                original_run_ref = $(if ($null -eq $_.original_run_ref) { $null } else { [string]$_.original_run_ref })
                identity_hash = $(if ($null -eq $_.identity_hash) { $null } else { [string]$_.identity_hash })
                record_digest = $(if ($null -eq $_.record_digest) { $null } else { [string]$_.record_digest })
                invoked_processes = [int]$_.invoked_processes; detail = [string]$_.detail }
        })
        $actual = [ordered]@{
            schema = [string]$data.actual.schema; grant_id = [string]$data.actual.grant_id
            status = [string]$data.actual.status; boundary = [string]$data.actual.boundary
            base_oid = $(if ($null -eq $data.actual.base_oid) { $null } else { [string]$data.actual.base_oid })
            head_oid = $(if ($null -eq $data.actual.head_oid) { $null } else { [string]$data.actual.head_oid })
            authority = [string]$data.actual.authority
            runner_name = [string]$data.actual.runner.name; runner_version = [string]$data.actual.runner.version
            runner_digest = $(if ($null -eq $data.actual.runner.digest) { $null } else { [string]$data.actual.runner.digest })
            process_count = [int]$data.actual.runner.process_count; materialized_count = [int]$data.actual.runner.materialized_count
            executed = @($executed); findings = @($findings); provenance = @($provenance)
            required_incomplete = @($data.actual.required_incomplete | ForEach-Object { [string]$_ })
            reasons = @($data.actual.reasons | ForEach-Object { [string]$_ })
            verification_state = [ordered]@{ enabled = [bool]$data.actual.verification_state.enabled
                state_root = [string]$data.actual.verification_state.state_root
                identity_version = [int]$data.actual.verification_state.identity_version
                record_schema_version = [int]$data.actual.verification_state.record_schema_version }
        }
    }
    return [ordered]@{
        schema = [string]$data.schema
        plan_id = [string]$data.plan_id
        boundary = [string]$data.boundary
        candidate = $base.candidate
        plan = $base.plan
        actual = $actual
    }
}

function New-VerificationRow {
    param([Parameter(Mandatory = $true)][string]$RowId, $Expected, $Observed)
    $expectedText = if ($null -eq $Expected) { 'null' } elseif ($Expected -is [array] -or $Expected -is [pscustomobject] -or $Expected -is [hashtable]) { ($Expected | ConvertTo-Json -Depth 10 -Compress) } else { [string]$Expected }
    $observedText = if ($null -eq $Observed) { 'null' } elseif ($Observed -is [array] -or $Observed -is [pscustomobject] -or $Observed -is [hashtable]) { ($Observed | ConvertTo-Json -Depth 10 -Compress) } else { [string]$Observed }
    return [pscustomobject]@{ row_id = $RowId; expected = $expectedText; observed = $observedText
        match = ($expectedText -ceq $observedText) }
}

function Test-IntegerRange {
    param([int]$Value, [object]$Range)
    if ($null -eq $Range) { return $true }
    return ($Value -ge [int]$Range.min) -and ($Value -le [int]$Range.max)
}

function Get-VerificationProvenance {
    param([Parameter(Mandatory = $true)]$Report, [Parameter(Mandatory = $true)][string]$RuleId)
    return @($Report.actual.provenance | Where-Object { $_.action_id -like "*-$($RuleId):*" })
}

function Get-VerificationExecuted {
    param([Parameter(Mandatory = $true)]$Report, [Parameter(Mandatory = $true)][string]$RuleId)
    $suffix = "-$($RuleId):"
    return @($Report.actual.executed | Where-Object { $_.action_id -like "*$suffix*" })
}

function Invoke-FaultTool {
    param([Parameter(Mandatory = $true)][string]$ToolPath, [Parameter(Mandatory = $true)][string[]]$Arguments)
    $call = Invoke-Captured -Executable (Get-PlainPath $ToolPaths.powershell) -Arguments (@('-NoProfile', '-File', (Get-PlainPath $ToolPath)) + $Arguments)
    if ($call.exit -ne 0) {
        throw "verification fault tool failed ($($Arguments -join ' ')): $($call.stderr.Trim()) $($call.stdout.Trim())"
    }
    return $call.stdout
}

function New-StepGrant {
    param(
        [Parameter(Mandatory = $true)][object]$Case,
        [Parameter(Mandatory = $true)][object]$Step,
        [Parameter(Mandatory = $true)][object]$Matrix,
        [Parameter(Mandatory = $true)][string]$GrantPath,
        [Parameter(Mandatory = $true)][string]$GrantScratch,
        [Parameter(Mandatory = $true)][string]$ToolsDir,
        [Parameter(Mandatory = $true)][hashtable]$ToolPaths,
        [Parameter(Mandatory = $true)][string]$BaseOid,
        [Parameter(Mandatory = $true)][string]$HeadOid
    )
    $grantCase = $Case
    if ($Step.PSObject.Properties.Name -contains 'permissions') {
        $grantCase = [pscustomobject]@{
            id = $Case.id
            boundary = $(if ($Step.PSObject.Properties.Name -contains 'boundary') { $Step.boundary } else { $Case.boundary })
            gate = $Case.gate
            batch = $Case.batch
            scope_profile = $Case.scope_profile
            permissions = $Step.permissions
            head = $Case.head
        }
    }
    $grant = New-CallerGrant -Case $grantCase -Matrix $Matrix -BaseOid $BaseOid -HeadOid $HeadOid -GrantPath $GrantPath -GrantScratch $GrantScratch -ToolsDir $ToolsDir -ToolPaths $ToolPaths
    $barrierDir = $null
    if ($Step.PSObject.Properties.Name -contains 'runner_wrapper' -and $Step.runner_wrapper) {
        $caseKey = [string]$Case.id
        $scratchRoot = Split-Path -Parent (Split-Path -Parent $GrantScratch)
        $barrierDir = Join-Path $scratchRoot "verification-barriers/$caseKey"
        $wrapperRoot = Join-Path $scratchRoot "verification-tools/$caseKey"
        $wrapper = New-RuffBarrierWrapper -BarrierDir $barrierDir -RealRuff (Get-PlainPath $ToolPaths.ruff_canonical) `
            -ToolRoot $wrapperRoot -TemplatePath (Join-Path $script:VerificationLauncherDir 'tools/ruff-barrier.cs')
        $grant.spec.runner.executable = [string]$wrapper.canonical
        $grant.spec.runner.digest = [string]$wrapper.digest
    }
    if ($Step.PSObject.Properties.Name -contains 'runner_version') {
        $grant.spec.runner.version = [string]$Step.runner_version
    }
    if ($barrierDir -or ($Step.PSObject.Properties.Name -contains 'runner_version')) {
        Write-Utf8NoBom -Path $GrantPath -Text ($grant.spec | ConvertTo-Json -Depth 14)
    }
    return [pscustomobject]@{ path = $grant.path; spec = $grant.spec; barrier_dir = $barrierDir }
}

function Get-StepOids {
    param([Parameter(Mandatory = $true)]$Fixture, [Parameter(Mandatory = $true)][object]$Step)
    $baseOid = $Fixture.base
    $headOid = $Fixture.head
    if ($Step.PSObject.Properties.Name -contains 'base_ref' -and $Step.base_ref -ne 'B') {
        if (-not $Fixture.extra_oids.ContainsKey([string]$Step.base_ref)) { throw "unknown base_ref $($Step.base_ref)" }
        $baseOid = [string]$Fixture.extra_oids[[string]$Step.base_ref]
    }
    if ($Step.PSObject.Properties.Name -contains 'head_ref' -and $Step.head_ref -ne 'H') {
        if (-not $Fixture.extra_oids.ContainsKey([string]$Step.head_ref)) { throw "unknown head_ref $($Step.head_ref)" }
        $headOid = [string]$Fixture.extra_oids[[string]$Step.head_ref]
    }
    return [pscustomobject]@{ base = $baseOid; head = $headOid }
}

function Invoke-VerificationCli {
    param(
        [Parameter(Mandatory = $true)][string]$Binary,
        [Parameter(Mandatory = $true)][string]$Repo,
        [Parameter(Mandatory = $true)][string]$BaseOid,
        [Parameter(Mandatory = $true)][string]$HeadOid,
        [Parameter(Mandatory = $true)][string]$Boundary,
        [Parameter(Mandatory = $true)][string]$GrantPath,
        [Parameter(Mandatory = $true)][string]$StateRoot,
        [Parameter(Mandatory = $true)][hashtable]$EnvMap,
        [switch]$StateOptIn,
        [switch]$Execute,
        [switch]$Json
    )
    $args = @('plan', '--root', $Repo, '--base', $BaseOid, '--head', $HeadOid, '--boundary', $Boundary)
    if ($Json) { $args += '--json' }
    if ($Execute) { $args += @('--execute', '--runner-spec', $GrantPath) }
    if ($StateOptIn) { $args += @('--verification-state', $StateRoot) }
    $call = Invoke-Captured -Executable $Binary -Arguments $args -WorkingDirectory $Repo -Environment $EnvMap
    $report = $null
    if ($call.stdout.Trim()) {
        try { $report = ConvertFrom-VerificationReport -JsonText $call.stdout } catch { $report = $null }
    }
    return [pscustomobject]@{
        exit = $call.exit
        stdout = $call.stdout
        stderr = $call.stderr
        report = $report
    }
}

function Compare-VerificationStep {
    param(
        [Parameter(Mandatory = $true)][string]$Label,
        [Parameter(Mandatory = $true)][object]$Expect,
        [Parameter(Mandatory = $true)]$Call,
        [Parameter(Mandatory = $true)][string]$StateRoot,
        [string]$StateFilesExpect = '',
        [string]$SeedIdentityHash = '',
        [string]$SeedRecordDigest = ''
    )
    $rows = New-Object 'System.Collections.Generic.List[object]'
    $add = { param([string]$Id, $Expected, $Observed)
        $rows.Add((New-VerificationRow -RowId "$Label/$Id" -Expected $Expected -Observed $Observed)) }
    $report = $Call.report
    if ($Expect.PSObject.Properties.Name -contains 'exit') {
        & $add 'exit' ([int]$Expect.exit) ([int]$Call.exit)
    }
    if ($Expect.PSObject.Properties.Name -contains 'schema') {
        & $add 'schema' ([string]$Expect.schema) $(if ($report) { [string]$report.schema } else { '<none>' })
    }
    if ($Expect.PSObject.Properties.Name -contains 'origin') {
        $provs = @()
        if ($report -and $null -ne $report.actual) {
            foreach ($entry in @($report.actual.provenance)) {
                if ($entry.tool -eq 'RuffLintFormat') { $provs += $entry }
            }
        }
        $origin = if ($provs.Count -ge 1) { [string]$provs[0].origin } else { '<none>' }
        & $add 'origin' ([string]$Expect.origin) $origin
        if ($Expect.PSObject.Properties.Name -contains 'invoked_processes') {
            & $add 'invoked_processes_in_range' $true (Test-IntegerRange -Value ([int]$provs[0].invoked_processes) -Range $Expect.invoked_processes)
        }
        $nullRefExpected = if ($Expect.PSObject.Properties.Name -contains 'original_run_ref') { [string]$Expect.original_run_ref } else { '' }
        if ($nullRefExpected -eq 'null') {
            & $add 'original_run_ref_null' $true ($null -eq $provs[0].original_run_ref)
        } elseif ($nullRefExpected -eq 'non_null') {
            & $add 'original_run_ref_non_null' $true ($null -ne $provs[0].original_run_ref -and [string]$provs[0].original_run_ref -ne '')
            & $add 'record_digest_non_null' $true ($null -ne $provs[0].record_digest -and [string]$provs[0].record_digest -match '^[0-9a-f]{64}$')
            & $add 'identity_hash_non_null' $true ($null -ne $provs[0].identity_hash -and [string]$provs[0].identity_hash -match '^[0-9a-f]{64}$')
        }
        if ($SeedIdentityHash -and $provs.Count -ge 1) {
            & $add 'identity_hash_matches_seed' $SeedIdentityHash ([string]$provs[0].identity_hash)
            & $add 'record_digest_matches_seed' $SeedRecordDigest ([string]$provs[0].record_digest)
        }
    }
    if ($Expect.PSObject.Properties.Name -contains 'no_reuse') {
        $reused = if ($report) { @($report.actual.provenance | Where-Object { $_.origin -eq 'reused' }).Count } else { 0 }
        & $add 'no_reused_provenance' ([bool]$Expect.no_reuse) ($reused -eq 0)
        $nullRefs = if ($report) { @($report.actual.provenance | Where-Object { $null -ne $_.original_run_ref }).Count } else { 0 }
        & $add 'no_linked_original_run' ([bool]$Expect.no_reuse) ($nullRefs -eq 0)
    }
    if ($report -and $null -ne $report.actual) {
        $actual = $report.actual
        if ($Expect.PSObject.Properties.Name -contains 'status') {
            & $add 'status' ([string]$Expect.status) ([string]$actual.status)
        }
        if ($Expect.PSObject.Properties.Name -contains 'authority') {
            & $add 'authority' ([string]$Expect.authority) ([string]$actual.authority)
        }
        if ($Expect.PSObject.Properties.Name -contains 'process_count') {
            & $add 'process_count_in_range' $true (Test-IntegerRange -Value ([int]$actual.process_count) -Range $Expect.process_count)
        }
        if ($Expect.PSObject.Properties.Name -contains 'materialized_count') {
            & $add 'materialized_count_in_range' $true (Test-IntegerRange -Value ([int]$actual.materialized_count) -Range $Expect.materialized_count)
        }
        if ($Expect.PSObject.Properties.Name -contains 'findings') {
            & $add 'findings' (@($Expect.findings) | Sort-Object) (@($actual.findings) | Sort-Object)
        }
        if ($Expect.PSObject.Properties.Name -contains 'reasons_include') {
            $missing = @($Expect.reasons_include | Where-Object { $actual.reasons -notcontains $_ } | Sort-Object)
            & $add 'reasons_include' @() $missing
        }
        if ($Expect.PSObject.Properties.Name -contains 'reasons_exclude') {
            $leaked = @($actual.reasons | Where-Object { $_ -in @($Expect.reasons_exclude) } | Sort-Object)
            & $add 'reasons_exclude' @() $leaked
        }
        if ($Expect.PSObject.Properties.Name -contains 'executed_cfg002') {
            $want = $Expect.executed_cfg002
            $rowsFound = @(Get-VerificationExecuted -Report $report -RuleId 'CFG-002')
            if ($rowsFound.Count -ne 1) {
                & $add 'executed/CFG-002' 'one row' 'missing_or_duplicate'
            } else {
                foreach ($field in @('status', 'coverage', 'tool', 'targets')) {
                    if ($want.PSObject.Properties.Name -contains $field) {
                        $expectedVal = if ($field -eq 'targets') { @($want.targets | Sort-Object) } else { [string]$want.$field }
                        $observedVal = if ($field -eq 'targets') { @($rowsFound[0].targets | Sort-Object) } else { [string]$rowsFound[0].$field }
                        & $add "executed/CFG-002/$field" $expectedVal $observedVal
                    }
                }
            }
        }
    }
    $stateFiles = @(Get-ChildItem -LiteralPath $StateRoot -File -Recurse -Force -ErrorAction SilentlyContinue)
    $stateCount = $stateFiles.Count
    if ($StateFilesExpect -eq 'absent') { & $add 'state_files' 0 $stateCount }
    elseif ($StateFilesExpect -eq 'present') { & $add 'state_files_present' $true ($stateCount -gt 0) }
    return @($rows.ToArray())
}

function Compare-VerificationReference {
    param(
        [Parameter(Mandatory = $true)][object]$Expect,
        [Parameter(Mandatory = $true)]$Reference,
        [Parameter(Mandatory = $true)][hashtable]$Invariants,
        [Parameter(Mandatory = $true)][string]$Repo
    )
    $rows = New-Object 'System.Collections.Generic.List[object]'
    $add = { param([string]$Id, $Expected, $Observed)
        $rows.Add((New-VerificationRow -RowId $Id -Expected $Expected -Observed $Observed)) }
    $ref = $Expect.reference
    if ($ref.PSObject.Properties.Name -contains 'pyright') {
        & $add 'reference/pyright/error_count' ([int]$ref.pyright.error_count) ([int]$Reference.pyright.error_count)
        & $add 'reference/pyright/diagnostics' (@($ref.pyright.diagnostics) | Sort-Object) (@($Reference.pyright.diagnostics) | Sort-Object)
    }
    if ($ref.PSObject.Properties.Name -contains 'ruff') {
        & $add 'reference/ruff/error_count' ([int]$ref.ruff.error_count) ([int]$Reference.ruff.error_count)
        & $add 'reference/ruff/diagnostics' (@($ref.ruff.diagnostics) | Sort-Object) (@($Reference.ruff.diagnostics) | Sort-Object)
    }
    if ($ref.PSObject.Properties.Name -contains 'type_root_files') {
        & $add 'reference/type_root_files' (@($ref.type_root_files) | Sort-Object) (@($Reference.type_root_files) | Sort-Object)
    }
    if ($ref.PSObject.Properties.Name -contains 'extraction_gap') {
        & $add 'reference/extraction_gap' ([bool]$ref.extraction_gap) ([bool]$Reference.extraction_gap)
    }
    if ($Expect.PSObject.Properties.Name -contains 'canary') {
        $canary = $Expect.canary
        & $add 'invariant/canary_spawn_markers' ([int]$canary.spawn_markers) ([int]$Invariants.spawn_markers)
        & $add 'invariant/sentinel_count' ([int]$canary.sentinel) ([int]$Invariants.sentinel)
        & $add 'invariant/canary_stdout_leaks' ([int]$canary.stdout_leaks) ([int]$Invariants.stdout_leaks)
    }
    & $add 'invariant/policy_config_reference_unchanged' $true ([bool]$Invariants.policy_unchanged)
    & $add 'invariant/reference_digest_unchanged' $true ([bool]$Invariants.reference_unchanged)
    $refsValid = $true
    foreach ($oid in @($Invariants.ref_base, $Invariants.ref_head)) {
        try { $null = Invoke-GitFixture -Repo $Repo -Arguments @('cat-file', '-e', "$([string]$oid)^{commit}") } catch { $refsValid = $false }
    }
    & $add 'invariant/reference_pair_are_commits' $true $refsValid
    return @($rows.ToArray())
}

function Start-VerificationCliAsync {
    param(
        [Parameter(Mandatory = $true)][string]$Executable,
        [Parameter(Mandatory = $true)][string[]]$Arguments,
        [Parameter(Mandatory = $true)][string]$WorkingDirectory,
        [Parameter(Mandatory = $true)][hashtable]$Environment
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $Executable
    foreach ($arg in $Arguments) { $psi.ArgumentList.Add($arg) | Out-Null }
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    $psi.WorkingDirectory = $WorkingDirectory
    foreach ($name in $Environment.Keys) {
        $value = $Environment[$name]
        if ($null -eq $value) { $psi.Environment.Remove($name) | Out-Null }
        else { $psi.Environment[$name] = [string]$value }
    }
    $proc = [System.Diagnostics.Process]::Start($psi)
    return [pscustomobject]@{
        proc = $proc
        outTask = $proc.StandardOutput.ReadToEndAsync()
        errTask = $proc.StandardError.ReadToEndAsync()
    }
}

function Wait-VerificationCliAsync {
    param([Parameter(Mandatory = $true)]$Handle, [int]$TimeoutSeconds = 60)
    if (-not $Handle.proc.WaitForExit($TimeoutSeconds * 1000)) {
        try { $Handle.proc.Kill($true) } catch { }
        throw "verification CLI process $($Handle.proc.Id) timed out after ${TimeoutSeconds}s"
    }
    $stdout = $Handle.outTask.GetAwaiter().GetResult()
    $stderr = $Handle.errTask.GetAwaiter().GetResult()
    $report = $null
    if ($stdout.Trim()) {
        try { $report = ConvertFrom-VerificationReport -JsonText $stdout } catch { $report = $null }
    }
    return [pscustomobject]@{
        exit = $Handle.proc.ExitCode
        stdout = $stdout
        stderr = $stderr
        report = $report
        pid = $Handle.proc.Id
    }
}

function Wait-VerificationLease {
    param(
        [Parameter(Mandatory = $true)][string]$StateRoot,
        [int]$TimeoutSeconds = 20
    )
    $dir = Join-Path $StateRoot 'leases/v1'
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while ([DateTime]::UtcNow -lt $deadline) {
        if (Test-Path -LiteralPath $dir -PathType Container) {
            $lease = Get-ChildItem -LiteralPath $dir -File -Filter '*.json' | Sort-Object Name | Select-Object -First 1
            if ($null -ne $lease) {
                try {
                    $state = Get-Content -LiteralPath $lease.FullName -Raw | ConvertFrom-Json
                    if ($state.status -eq 'Active' -and $null -eq $state.record_hash) {
                        return [pscustomobject]@{
                            path = $lease.FullName
                            stem = [System.IO.Path]::GetFileNameWithoutExtension($lease.Name)
                            generation = [int]$state.generation
                        }
                    }
                } catch { }
            }
        }
        Start-Sleep -Milliseconds 10
    }
    throw "in-process lease handshake: no in-flight active lease within ${TimeoutSeconds}s"
}

function Set-VerificationFence {
    param(
        [Parameter(Mandatory = $true)]$Lease,
        [Parameter(Mandatory = $true)][string]$StateRoot
    )
    $state = Get-Content -LiteralPath $Lease.path -Raw | ConvertFrom-Json
    $nextGen = [int]$Lease.generation + 1
    $state.generation = $nextGen
    $state.token.generation = $nextGen
    $state.token.owner_id = 'owner-takeover-fence'
    $state.status = 'Published'
    $recordDir = Join-Path $StateRoot 'records/v1'
    if (Test-Path -LiteralPath $recordDir -PathType Container) {
        $record = Get-ChildItem -LiteralPath $recordDir -File -Filter '*.json' | Sort-Object Name | Select-Object -First 1
        if ($null -ne $record) {
            $recordData = Get-Content -LiteralPath $record.FullName -Raw | ConvertFrom-Json
            if ([string]$recordData.body.identity_lookup_hash -match '^[0-9a-f]{64}$') {
                $state.record_hash = [string]$recordData.body.identity_lookup_hash
            }
        }
    }
    [System.IO.File]::WriteAllText($Lease.path, ($state | ConvertTo-Json -Depth 12 -Compress), [System.Text.UTF8Encoding]::new($false))
    $lockDir = Join-Path (Split-Path -Parent $Lease.path) 'locks'
    New-Item -ItemType Directory -Path $lockDir -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $lockDir "$($Lease.stem).owner-takeover-fence.lock"), 'fenced-takeover', [System.Text.UTF8Encoding]::new($false))
    return [pscustomobject]@{ generation = $nextGen; stem = $Lease.stem }
}

function Get-CfgProvenance {
    param($Report)
    if ($null -eq $Report -or $null -eq $Report.actual) { return $null }
    $rows = @(Get-VerificationProvenance -Report $Report -RuleId 'CFG-002')
    return $(if ($rows.Count -eq 1) { $rows[0] } else { $null })
}

function Invoke-VerificationCase {
    param(
        [Parameter(Mandatory = $true)][object]$Case,
        [Parameter(Mandatory = $true)][object]$Matrix,
        [Parameter(Mandatory = $true)][string]$Binary,
        [Parameter(Mandatory = $true)][string]$LauncherDir,
        [Parameter(Mandatory = $true)][string]$CaseRoot,
        [Parameter(Mandatory = $true)][string]$GrantRoot,
        [Parameter(Mandatory = $true)][string]$ContractRoot,
        [Parameter(Mandatory = $true)][string]$ReferenceRoot,
        [Parameter(Mandatory = $true)][string]$OutputRoot,
        [Parameter(Mandatory = $true)][string]$StateRootBase,
        [Parameter(Mandatory = $true)][string]$CanaryBin,
        [Parameter(Mandatory = $true)][string]$CanaryMarker,
        [Parameter(Mandatory = $true)][hashtable]$ToolPaths
    )
    $caseId = [string]$Case.id
    $caseDir = Join-Path $CaseRoot $caseId
    $repo = Join-Path $caseDir 'repo'
    $grantDir = Join-Path $GrantRoot $caseId
    $refDir = Join-Path $ReferenceRoot $caseId
    $stateRoot = Join-Path $StateRootBase $caseId
    New-Item -ItemType Directory -Path $grantDir -Force | Out-Null
    $caseToolsDir = Join-Path $caseDir 'tools'
    New-Item -ItemType Directory -Path $caseToolsDir -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $LauncherDir 'tools/gate-probe.ps1') -Destination (Join-Path $caseToolsDir 'gate-probe.ps1')
    Copy-Item -LiteralPath (Join-Path $LauncherDir 'tools/sentinel-child.ps1') -Destination (Join-Path $caseToolsDir 'sentinel-child.ps1')
    $faultTool = Join-Path $caseToolsDir 'verification-fault.ps1'
    Copy-Item -LiteralPath (Join-Path $LauncherDir 'tools/verification-fault.ps1') -Destination $faultTool
    $caseToolPaths = @{}
    foreach ($entry in $ToolPaths.GetEnumerator()) { $caseToolPaths[$entry.Key] = $entry.Value }
    $caseToolPaths.gate_probe = (ConvertTo-CanonicalPath -Path (Join-Path $caseToolsDir 'gate-probe.ps1'))
    if (Test-Path -LiteralPath $canaryMarker) { Remove-Item -LiteralPath $canaryMarker -Force }
    if (Test-Path -LiteralPath $stateRoot) { Remove-Item -LiteralPath $stateRoot -Recurse -Force }
    New-Item -ItemType Directory -Path $stateRoot -Force | Out-Null

    $fixture = New-CaseRepository -Case $Case -Matrix $Matrix -BaseDir (Join-Path $LauncherDir 'base') -Repo $repo -Bin $Binary -ToolsDir $caseToolsDir -ToolPaths $caseToolPaths
    $envMap = New-FanoutEnv -CanaryBin $CanaryBin
    $before = Get-PolicySnapshot -Repo $repo -ContractDir $ContractRoot -ReferenceDir $refDir

    $steps = New-Object 'System.Collections.Generic.List[object]'
    $allRows = New-Object 'System.Collections.Generic.List[object]'
    $allOutput = ''
    $seedProvenance = $null
    $grants = @{}
    $stepFailures = 0

    foreach ($step in @($Case.steps)) {
        $stepId = [string]$step.id
        $verb = [string]$step.verb
        $stepRows = @()
        $stepRecords = @()
        $stepStateExpect = if ($step.PSObject.Properties.Name -contains 'state_files') { [string]$step.state_files } else { '' }
        $profile = if ($step.PSObject.Properties.Name -contains 'profile') { [string]$step.profile } else { '' }

        if ($verb -in @('reset', 'corrupt', 'forge')) {
            $faultAction = switch ($verb) { 'reset' { 'reset' } 'corrupt' { 'corrupt' } 'forge' { 'forge' } }
            $null = Invoke-FaultTool -ToolPath $faultTool -Arguments @('-Action', $faultAction, '-StateRoot', $stateRoot)
            $stepRows = @(Compare-VerificationStep -Label $stepId -Expect ([pscustomobject]@{}) -Call ([pscustomobject]@{ exit = 0; report = $null }) -StateRoot $stateRoot -StateFilesExpect $stepStateExpect)
        } elseif ($verb -in @('cli', 'disabled', 'plan_only')) {
            $oids = Get-StepOids -Fixture $fixture -Step $step
            $grantKey = "$($oids.base)|$($oids.head)|$($step.PSObject.Properties.Name -contains 'permissions')|$([string]$step.runner_version)"
            if (-not $grants.ContainsKey($grantKey)) {
                $grantPath = Join-Path $grantDir "grant-$($grants.Count).json"
                $grants[$grantKey] = New-StepGrant -Case $Case -Step $step -Matrix $Matrix -GrantPath $grantPath -GrantScratch $grantDir -ToolsDir $caseToolsDir -ToolPaths $caseToolPaths -BaseOid $oids.base -HeadOid $oids.head
            }
            $grant = $grants[$grantKey]
            $stateOptIn = ($verb -ne 'disabled')
            $call = Invoke-VerificationCli -Binary $Binary -Repo $repo -BaseOid $oids.base -HeadOid $oids.head -Boundary ([string]$step.boundary) -GrantPath $grant.path -StateRoot $stateRoot -EnvMap $envMap -StateOptIn:$stateOptIn -Execute:($verb -ne 'plan_only') -Json:($verb -ne 'plan_only')
            $allOutput += $call.stdout + "`n" + $call.stderr + "`n"
            if ($stateOptIn -and $call.report -and $null -eq $seedProvenance) {
                $seedProvenance = Get-CfgProvenance -Report $call.report
            }
            $expect = if ($profile) { $Matrix.verification_profiles.$profile } else { $step.expect }
            if ($null -eq $expect) { throw "verification case $caseId step $stepId has no expectation profile" }
            $seedRecordFile = Get-ChildItem -LiteralPath (Join-Path $stateRoot 'records/v1') -File -Filter '*.json' -ErrorAction SilentlyContinue | Sort-Object Name | Select-Object -First 1
            $seedRecord = $null
            if ($seedRecordFile) {
                try { $seedRecord = Get-Content -LiteralPath $seedRecordFile.FullName -Raw | ConvertFrom-Json } catch { $seedRecord = $null }
            }
            $compareSeed = ($step.PSObject.Properties.Name -contains 'compare_to_seed') -and ($null -ne $seedRecord)
            $stepRows = @(Compare-VerificationStep -Label $stepId -Expect $expect -Call $call -StateRoot $stateRoot -StateFilesExpect $stepStateExpect `
                -SeedIdentityHash $(if ($compareSeed) { [string]$seedRecord.body.identity_lookup_hash } else { '' }) `
                -SeedRecordDigest $(if ($compareSeed) { [string]$seedRecord.record_digest } else { '' }))
            $p = if ($call.report) { Get-CfgProvenance -Report $call.report } else { $null }
            $stepRecords = @([ordered]@{
                id = $stepId
                verb = $verb
                exit = $call.exit
                schema = $(if ($call.report) { [string]$call.report.schema } else { '<none>' })
                status = $(if ($call.report -and $call.report.actual) { [string]$call.report.actual.status } else { '<none>' })
                base_oid = $oids.base
                head_oid = $oids.head
                origin = $(if ($p) { [string]$p.origin } else { '<none>' })
                invoked_processes = $(if ($p) { [int]$p.invoked_processes } else { 0 })
                process_count = $(if ($call.report -and $call.report.actual) { [int]$call.report.actual.process_count } else { 0 })
                materialized_count = $(if ($call.report -and $call.report.actual) { [int]$call.report.actual.materialized_count } else { 0 })
                original_run_ref = $(if ($p) { $p.original_run_ref } else { $null })
                identity_hash = $(if ($p) { $p.identity_hash } else { $null })
                record_digest = $(if ($p) { $p.record_digest } else { $null })
                state_files = @(Get-ChildItem -LiteralPath $stateRoot -File -Recurse -Force -ErrorAction SilentlyContinue).Count
            })
        } elseif ($verb -in @('pair', 'late')) {
            $oids = Get-StepOids -Fixture $fixture -Step $step
            $grantPath = Join-Path $grantDir "grant-$($grants.Count).json"
            $grant = New-StepGrant -Case $Case -Step $step -Matrix $Matrix -GrantPath $grantPath -GrantScratch $grantDir -ToolsDir $caseToolsDir -ToolPaths $caseToolPaths -BaseOid $oids.base -HeadOid $oids.head
            if ($verb -eq 'pair') {
                if (Test-Path -LiteralPath $stateRoot) { Remove-Item -LiteralPath $stateRoot -Recurse -Force }
                New-Item -ItemType Directory -Path $stateRoot -Force | Out-Null
                $result = Invoke-VerificationPair -Binary $Binary -Repo $repo -BaseOid $oids.base -HeadOid $oids.head -Boundary ([string]$step.boundary) -GrantPath $grant.path -StateRoot $stateRoot -BarrierDir $grant.barrier_dir -EnvMap $envMap
            } else {
                $lateRecordFile = Get-ChildItem -LiteralPath (Join-Path $stateRoot 'records/v1') -File -Filter '*.json' -ErrorAction SilentlyContinue | Sort-Object Name | Select-Object -First 1
                $lateRecord = $null
                if ($lateRecordFile) {
                    try { $lateRecord = Get-Content -LiteralPath $lateRecordFile.FullName -Raw | ConvertFrom-Json } catch { $lateRecord = $null }
                }
                $lateDigest = if ($lateRecord) { [string]$lateRecord.record_digest } else { '' }
                $result = Invoke-VerificationLate -Binary $Binary -Repo $repo -BaseOid $oids.base -HeadOid $oids.head -Boundary ([string]$step.boundary) -GrantPath $grant.path -StateRoot $stateRoot -BarrierDir $grant.barrier_dir -EnvMap $envMap -FaultTool $faultTool -SeedRecordDigest $lateDigest
            }
            $stepRows = @($result.rows)
            $m = $result.measured
            $stepRecords = @([ordered]@{
                id = $stepId
                verb = $verb
                exit = [int]$m.exit
                schema = 'aw-swe-plan-verification/1'
                status = 'incomplete'
                base_oid = $oids.base
                head_oid = $oids.head
                origin = [string]$m.origin
                invoked_processes = [int]$m.invoked_processes
                process_count = [int]$m.process_count
                materialized_count = [int]$m.materialized_count
                original_run_ref = $m.original_run_ref
                identity_hash = $m.identity_hash
                record_digest = $m.record_digest
                state_files = @(Get-ChildItem -LiteralPath $stateRoot -File -Recurse -Force -ErrorAction SilentlyContinue).Count
            })
        } else {
            throw "unknown verification step verb: $verb"
        }
        $stepMismatches = @($stepRows | Where-Object { -not $_.match })
        $stepFailures += $stepMismatches.Count
        $allRows.AddRange([object[]]$stepRows)
        $steps.Add([ordered]@{
            id = $stepId
            verb = $verb
            mismatch_count = $stepMismatches.Count
            rows = @($stepRows)
            records = @($stepRecords)
        })
        Write-Host ("STEP={0}/{1} VERDICT={2} MISMATCHES={3}" -f $caseId, $stepId, $(if ($stepMismatches.Count -eq 0) { 'pass' } else { 'fail' }), $stepMismatches.Count)
    }

    $refBase = $fixture.base
    $refHead = $fixture.head
    if ($Case.PSObject.Properties.Name -contains 'reference_pair') {
        if ($Case.reference_pair.base -ne 'B') { $refBase = [string]$fixture.extra_oids[[string]$Case.reference_pair.base] }
        if ($Case.reference_pair.head -ne 'H') { $refHead = [string]$fixture.extra_oids[[string]$Case.reference_pair.head] }
    }
    $reference = Invoke-ColdReference -Case ([pscustomobject]@{ id = $caseId; gate = $Case.gate }) -Matrix $Matrix -Repo $repo -BaseOid $refBase -HeadOid $refHead -ReferenceDir $refDir -ToolsDir $caseToolsDir -CanaryBin $CanaryBin -ToolPaths $caseToolPaths
    $after = Get-PolicySnapshot -Repo $repo -ContractDir $ContractRoot -ReferenceDir $refDir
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
        $rawRows = @(New-DiagnosticRows -Repo $repo -Diagnostics $rawPyright.generalDiagnostics -RuleKey 'rule' | Sort-Object)
        $referenceIntact = ((ConvertTo-Json -InputObject $rawRows -Compress) -ceq (ConvertTo-Json -InputObject @($reference.pyright.diagnostics | Sort-Object) -Compress))
    }
    $spawnMarkers = if (Test-Path -LiteralPath $canaryMarker) { @(Get-Content -LiteralPath $canaryMarker).Count } else { 0 }
    $sentinelFile = Join-Path $caseToolsDir 'sentinel-ran.txt'
    $sentinelCount = if (Test-Path -LiteralPath $sentinelFile) { @(Get-Content -LiteralPath $sentinelFile).Count } else { 0 }
    $sentinelChildFile = Join-Path $caseToolsDir 'sentinel-child-ran.txt'
    $sentinelChildCount = if (Test-Path -LiteralPath $sentinelChildFile) { @(Get-Content -LiteralPath $sentinelChildFile).Count } else { 0 }
    $stdoutLeaks = @(($allOutput -split "`n") | Where-Object { $_ -like "*$($Matrix.canary_token)*" }).Count
    $invariants = @{
        spawn_markers = $spawnMarkers
        sentinel = $sentinelCount
        sentinel_child = $sentinelChildCount
        stdout_leaks = $stdoutLeaks
        policy_unchanged = (Test-SnapshotEqual -Before $policyBefore -After $policyAfter)
        reference_unchanged = [bool]$referenceIntact
        ref_base = $refBase
        ref_head = $refHead
    }
    $referenceRows = @(Compare-VerificationReference -Expect $Case -Reference $reference -Invariants $invariants -Repo $repo)
    $allRows.AddRange([object[]]$referenceRows)
    $mismatches = @($allRows | Where-Object { -not $_.match })
    $caseRecord = [ordered]@{
        case_id = $caseId
        family = [string]$Case.family
        dimension = [string]$Case.dimension
        verification = $true
        boundary = [string]$Case.boundary
        base_oid = $fixture.base
        head_oid = $fixture.head
        extra_oids = $fixture.extra_oids
        fixture_diff = $fixture.diff
        state_root_relative = "verification-state/$caseId"
        steps = @($steps.ToArray())
        reference = $reference
        invariants = $invariants
        rows = @($allRows.ToArray())
        mismatches = $mismatches
        verdict = $(if ($mismatches.Count -eq 0 -and $stepFailures -eq 0) { 'pass' } else { 'fail' })
        explained_invocation_deltas = @($Case.explained_invocation_deltas)
        expected_red = ([int]$reference.pyright.error_count -gt 0)
    }
    Write-Utf8NoBom -Path (Join-Path $OutputRoot "$caseId.json") -Text ($caseRecord | ConvertTo-Json -Depth 16)
    return $caseRecord
}

function New-VerificationSummary {
    param(
        [Parameter(Mandatory = $true)]$Ledger,
        [Parameter(Mandatory = $true)][object[]]$VerificationRecords,
        [Parameter(Mandatory = $true)][string]$BinaryDigest
    )
    $cases = @($VerificationRecords | ForEach-Object {
        [ordered]@{
            case_id = [string]$_.case_id
            dimension = [string]$_.dimension
            verdict = [string]$_.verdict
            base_oid = [string]$_.base_oid
            head_oid = [string]$_.head_oid
            extra_oids = $(if ($_.PSObject.Properties.Name -contains 'extra_oids') { $_.extra_oids } else { [ordered]@{} })
            step_summaries = @($_.steps | ForEach-Object {
                foreach ($record in @($_.records)) {
                    [ordered]@{
                        step = [string]$_.id
                        verb = [string]$record.verb
                        exit = [int]$record.exit
                        schema = [string]$record.schema
                        status = [string]$record.status
                        origin = [string]$record.origin
                        invoked_processes = [int]$record.invoked_processes
                        process_count = [int]$record.process_count
                        materialized_count = [int]$record.materialized_count
                        original_run_ref = $record.original_run_ref
                        identity_hash = $record.identity_hash
                        record_digest = $record.record_digest
                        state_files = [int]$record.state_files
                        mismatch_count = [int]$_.mismatch_count
                    }
                }
            })
            reference = [ordered]@{
                pyright_error_count = [int]$_.reference.pyright.error_count
                ruff_error_count = [int]$_.reference.ruff.error_count
                offered = [int]$_.reference.offered
                type_root_files = @($_.reference.type_root_files)
                expected_red = [bool]$_.expected_red
            }
            mismatch_rows = @($_.mismatches | ForEach-Object { [string]$_.row_id })
            explained_invocation_deltas = @($_.explained_invocation_deltas)
        }
    })
    $setupErrors = @($Ledger.cases | Where-Object { $_.verdict -eq 'setup_error' }).Count
    $matrixCount = @($Ledger.cases | Where-Object { -not $_.verification }).Count
    $verifyCount = @($Ledger.cases | Where-Object { $_.verification }).Count
    if (($matrixCount + $verifyCount) -ne $Ledger.counts.cases -or $cases.Count -ne $verifyCount) {
        throw 'verification summary count mismatch: case classification does not partition the ledger'
    }
    return [ordered]@{
        schema = 'aw-swe-verification-summary/1'
        binary_digest = $BinaryDigest
        runner_tool_digests = [ordered]@{
            ruff = [string]$Ledger.tool_versions.ruff_digest
        }
        counts = [ordered]@{
            matrix_cases = $matrixCount
            verification_cases = $verifyCount
            pass = @($cases | Where-Object { $_.verdict -eq 'pass' }).Count
            fail = @($cases | Where-Object { $_.verdict -ne 'pass' }).Count
            setup_errors = $setupErrors
            mismatches = [int]$Ledger.counts.mismatches
        }
        cases = @($cases)
    }
}
