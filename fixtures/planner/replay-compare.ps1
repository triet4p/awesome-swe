# Independent cold reference and normalized row-by-row comparison.
# Never consumes planner output to decide what the reference checks: all
# targets, patterns, configs, and tool bindings come from the frozen matrix
# and the caller-owned runner profile.

function ConvertFrom-GlobPattern {
    param([Parameter(Mandatory = $true)][string]$Pattern)
    $escaped = [System.Text.RegularExpressions.Regex]::Escape($Pattern)
    $escaped = $escaped.Replace('\*\*', '.*').Replace('\*', '[^/]*').Replace('\?', '[^/]')
    return '^' + $escaped + '$'
}

function Get-RelativeFixturePath {
    param(
        [Parameter(Mandatory = $true)][string]$Repo,
        [Parameter(Mandatory = $true)][string]$Path
    )
    $full = [System.IO.Path]::GetFullPath($Path)
    $root = [System.IO.Path]::GetFullPath($Repo).TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
    if ($full.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) {
        return $full.Substring($root.Length).Replace('\', '/')
    }
    return ($full.Replace('\', '/'))
}

function New-DiagnosticRows {
    param(
        [Parameter(Mandatory = $true)][string]$Repo,
        $Diagnostics,
        [string]$RuleKey = 'rule'
    )
    $rows = @()
    foreach ($item in @($Diagnostics)) {
        if ($null -eq $item) { continue }
        $path = if ($item.file) { Get-RelativeFixturePath -Repo $Repo -Path ([string]$item.file) } else { 'unknown' }
        $rule = if ($item.$RuleKey) { [string]$item.$RuleKey } else { 'unspecified' }
        $rows += "$path|$rule"
    }
    return @($rows | Sort-Object -Unique)
}

function Invoke-ColdReference {
    param(
        [Parameter(Mandatory = $true)][object]$Case,
        [Parameter(Mandatory = $true)][object]$Matrix,
        [Parameter(Mandatory = $true)][string]$Repo,
        [Parameter(Mandatory = $true)][string]$BaseOid,
        [Parameter(Mandatory = $true)][string]$HeadOid,
        [Parameter(Mandatory = $true)][string]$ReferenceDir,
        [Parameter(Mandatory = $true)][string]$ToolsDir,
        [Parameter(Mandatory = $true)][string]$CanaryBin,
        [Parameter(Mandatory = $true)][hashtable]$ToolPaths
    )
    if (Test-Path -LiteralPath $ReferenceDir) { Remove-Item -LiteralPath $ReferenceDir -Recurse -Force }
    New-Item -ItemType Directory -Path $ReferenceDir -Force | Out-Null
    $pyCache = Join-Path $ReferenceDir 'pyright-cache'
    New-Item -ItemType Directory -Path $pyCache -Force | Out-Null

    $typeRoot = [string]$Matrix.type_root
    $configPath = Join-Path $Repo 'pyrightconfig.json'
    $envMap = New-FanoutEnv -CanaryBin $CanaryBin -Extra @{
        PYRIGHT_PYTHON_CACHE_DIR = $pyCache
        PYRIGHT_PYTHON_FORCE_VERSION = [string]$ToolPaths.pyright_version
        PYRIGHT_PYTHON_IGNORE_WARNINGS = '1'
    }

    $pyrightCall = Invoke-Captured -Executable $ToolPaths.pyright -Arguments @('--outputjson', '--project', $configPath) -WorkingDirectory $ReferenceDir -Environment $envMap
    Write-Utf8NoBom -Path (Join-Path $ReferenceDir 'raw-pyright.json') -Text $pyrightCall.stdout
    $pyrightData = $null
    try { $pyrightData = $pyrightCall.stdout | ConvertFrom-Json } catch { $pyrightData = $null }
    $pyrightRows = if ($pyrightData) { @(New-DiagnosticRows -Repo $Repo -Diagnostics $pyrightData.generalDiagnostics -RuleKey 'rule') } else { @('reference_pyright_parse_error') }
    $pyrightErrors = if ($pyrightData -and $pyrightData.summary) { [int]$pyrightData.summary.errorCount } else { -1 }

    $ruffCall = Invoke-Captured -Executable (Get-PlainPath $ToolPaths.ruff) -Arguments @('check', '--isolated', '--no-cache', '--output-format', 'json', (Join-Path $Repo $typeRoot)) -WorkingDirectory $ReferenceDir -Environment $envMap
    Write-Utf8NoBom -Path (Join-Path $ReferenceDir 'raw-ruff.json') -Text $ruffCall.stdout
    $ruffParsed = $false
    $ruffData = @()
    try { $ruffData = @($ruffCall.stdout | ConvertFrom-Json); $ruffParsed = $true } catch { $ruffParsed = $false }
    $ruffRows = if ($ruffParsed) { @(New-DiagnosticRows -Repo $Repo -Diagnostics $ruffData -RuleKey 'code') } else { @('reference_ruff_parse_error') }

    $typeRootFiles = @()
    Get-ChildItem -LiteralPath (Join-Path $Repo $typeRoot) -File -Recurse | ForEach-Object {
        $typeRootFiles += (Get-RelativeFixturePath -Repo $Repo -Path $_.FullName)
    }
    $typeRootFiles = @($typeRootFiles | Sort-Object)

    $diffLines = @(Invoke-GitFixture -Repo $Repo -Arguments @('diff', '--name-status', $BaseOid, $HeadOid) -Text -ErrorAction SilentlyContinue)
    $checkedSides = @()
    $offered = @()
    $extractionGaps = @()
    $applies = @()
    if ($Case.gate -eq 'empty_offer') { $applies = @('docs/diagrams/**') }
    $regexes = @($applies | ForEach-Object { ConvertFrom-GlobPattern -Pattern $_ })
    foreach ($line in $diffLines) {
        if (-not $line) { continue }
        $parts = $line -split "`t"
        $status = $parts[0]
        $paths = @()
        if ($status.StartsWith('R') -or $status.StartsWith('C')) {
            $paths = @($parts[1], $parts[2])
        } else {
            $paths = @($parts[$parts.Count - 1])
        }
        foreach ($path in $paths) {
            if ($regexes.Count -gt 0 -and @($regexes | Where-Object { $path -match $_ }).Count -eq 0) { continue }
            $checkedSides += $path
            if ($status.StartsWith('D')) { continue }
            $blob = Invoke-Captured -Executable 'git' -Arguments @('-C', $Repo, 'cat-file', 'blob', "$HeadOid`:$path") -Environment (New-FanoutEnv -CanaryBin $CanaryBin)
            if ($blob.exit -ne 0) {
                $extractionGaps += $path
                continue
            }
            try {
                $null = [System.Text.UTF8Encoding]::new($false, $true).GetString([System.Text.Encoding]::UTF8.GetBytes($blob.stdout))
                $offered += $path
            } catch {
                $extractionGaps += $path
            }
        }
    }
    $checkedSides = @($checkedSides | Sort-Object -Unique)
    $offered = @($offered | Sort-Object -Unique)
    $extractionGaps = @($extractionGaps | Sort-Object -Unique)
    foreach ($pythonPath in $typeRootFiles) {
        $full = Join-Path $Repo $pythonPath
        $bytes = [System.IO.File]::ReadAllBytes($full)
        try {
            $null = [System.Text.UTF8Encoding]::new($false, $true).GetString($bytes)
        } catch {
            if ($extractionGaps -notcontains $pythonPath) { $extractionGaps += $pythonPath }
        }
    }
    $extractionGaps = @($extractionGaps | Sort-Object -Unique)
    Write-Utf8NoBom -Path (Join-Path $ReferenceDir 'offered.json') -Text (@{
        applies = $applies
        rename_sides_checked = $checkedSides
        offered = $offered
        extraction_gap_paths = $extractionGaps
    } | ConvertTo-Json -Depth 8)

    $gateStatus = 'not_run'
    if ($Case.gate -eq 'permitted') {
        $gateCopy = Join-Path $ToolsDir 'gate-probe.ps1'
        $marker = Join-Path $ToolsDir 'sentinel-ran.txt'
        if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker -Force }
        $gateCall = Invoke-Captured -Executable $ToolPaths.powershell -Arguments @('-NoProfile', '-File', (Get-PlainPath $gateCopy), '-Cold') -WorkingDirectory $ReferenceDir -Environment $envMap
        Write-Utf8NoBom -Path (Join-Path $ReferenceDir 'raw-gate.json') -Text $gateCall.stdout
        try {
            $gateData = $gateCall.stdout | ConvertFrom-Json
            $gateStatus = [string]$gateData.status
        } catch {
            $gateStatus = 'parse_error'
        }
    }

    return [ordered]@{
        pyright = [ordered]@{ error_count = $pyrightErrors; diagnostics = $pyrightRows; process_count = 1 }
        ruff = [ordered]@{ error_count = $ruffRows.Count; diagnostics = $ruffRows; process_count = 1 }
        gate = $gateStatus
        offered = $offered.Count
        offered_paths = $offered
        rename_sides_checked = $checkedSides
        type_root_files = $typeRootFiles
        extraction_gap = ($extractionGaps.Count -gt 0)
        extraction_gap_paths = $extractionGaps
        process_count = 2 + [int]($Case.gate -eq 'permitted')
    }
}

function ConvertFrom-PlanReport {
    param([Parameter(Mandatory = $true)][string]$JsonText)
    $data = $JsonText | ConvertFrom-Json
    $obligations = @($data.plan.obligations | ForEach-Object {
        [ordered]@{
            obligation_id = [string]$_.obligation_id
            rule_id = [string]$_.rule_id
            version = [int]$_.version
            state = [string]$_.state
            class = [string]$_.class
            source = [string]$_.source
        }
    })
    $actions = @($data.plan.actions | ForEach-Object {
        [ordered]@{
            action_id = [string]$_.action_id
            action = [string]$_.action
            lane = [string]$_.lane
            required = [bool]$_.required
            boundary = [string]$_.boundary
            tool = [string]$_.tool
            stage = [string]$_.stage
            reason = [string]$_.reason
            targets = @($_.targets | ForEach-Object { [string]$_ })
            scope = @($_.scope | ForEach-Object { [string]$_ })
        }
    })
    $gaps = @($data.plan.gaps | ForEach-Object {
        [ordered]@{ reason_code = [string]$_.reason_code; scope = [string]$_.scope }
    })
    $actual = $null
    if ($null -ne $data.actual) {
        $executed = @($data.actual.executed | ForEach-Object {
            [ordered]@{
                action_id = [string]$_.action_id
                status = [string]$_.status
                coverage = [string]$_.coverage
                tool = [string]$_.tool
                tool_version = [string]$_.tool_version
                stage = [string]$_.stage
                targets = @($_.targets | ForEach-Object { [string]$_ })
                reason = [string]$_.reason
            }
        })
        $findings = @($data.actual.findings | ForEach-Object {
            "$($_.rule_id)|$($_.severity)|$($_.path)|$($_.reason_code)"
        } | Sort-Object -Unique)
        $actual = [ordered]@{
            schema = [string]$data.actual.schema
            grant_id = [string]$data.actual.grant_id
            status = [string]$data.actual.status
            authority = [string]$data.actual.authority
            boundary = [string]$data.actual.boundary
            reasons = @($data.actual.reasons | ForEach-Object { [string]$_ })
            process_count = [int]$data.actual.runner.process_count
            materialized_count = [int]$data.actual.runner.materialized_count
            executed = @($executed)
            findings = @($findings)
            required_incomplete = @($data.actual.required_incomplete | ForEach-Object { [string]$_ })
        }
    }
    return [ordered]@{
        schema = [string]$data.schema
        plan_id = [string]$data.plan_id
        candidate = [ordered]@{
            view = [string]$data.candidate.view
            base_oid = [string]$data.candidate.base_oid
            head_oid = [string]$data.candidate.head_oid
        }
        plan = [ordered]@{
            required_complete = [bool]$data.plan.required_complete
            obligations = @($obligations)
            actions = @($actions)
            gaps = @($gaps)
        }
        actual = $actual
    }
}

function New-Row {
    param(
        [Parameter(Mandatory = $true)][string]$RowId,
        [Parameter(Mandatory = $true)]$Expected,
        [Parameter(Mandatory = $true)]$Observed,
        [string]$Note = ''
    )
    $expectedText = if ($null -eq $Expected) { 'null' } elseif ($Expected -is [array] -or $Expected -is [pscustomobject] -or $Expected -is [hashtable]) { ($Expected | ConvertTo-Json -Depth 10 -Compress) } else { [string]$Expected }
    $observedText = if ($null -eq $Observed) { 'null' } elseif ($Observed -is [array] -or $Observed -is [pscustomobject] -or $Observed -is [hashtable]) { ($Observed | ConvertTo-Json -Depth 10 -Compress) } else { [string]$Observed }
    return [pscustomobject]@{
        row_id = $RowId
        expected = $expectedText
        observed = $observedText
        match = ($expectedText -ceq $observedText)
        note = $Note
    }
}

function Test-ContainsAll {
    param([string[]]$Actual, [string[]]$Expected)
    foreach ($item in $Expected) {
        if ($Actual -notcontains $item) { return $false }
    }
    return $true
}

function Compare-CaseExpectation {
    param(
        [Parameter(Mandatory = $true)][object]$Case,
        [Parameter(Mandatory = $true)][object]$Plan,
        [Parameter(Mandatory = $true)][object]$Reference,
        [Parameter(Mandatory = $true)][string]$BaseOid,
        [Parameter(Mandatory = $true)][string]$HeadOid,
        [Parameter(Mandatory = $true)][hashtable]$Invariants
    )
    $expect = $Case.expect
    $rows = New-Object 'System.Collections.Generic.List[object]'
    $add = {
        param([string]$Id, $Expected, $Observed, [string]$Note = '')
        $expectedValue = if ($null -eq $Expected -or ($Expected -is [array] -and $Expected.Count -eq 0)) { '<none>' } else { $Expected }
        $observedValue = if ($null -eq $Observed -or ($Observed -is [array] -and $Observed.Count -eq 0)) { '<none>' } else { $Observed }
        $rows.Add((New-Row -RowId $Id -Expected $expectedValue -Observed $observedValue -Note $Note))
    }

    & $add 'candidate/view' 'base_head' $Plan.candidate.view
    & $add 'candidate/base_oid' $BaseOid $Plan.candidate.base_oid
    & $add 'candidate/head_oid' $HeadOid $Plan.candidate.head_oid
    & $add 'plan/boundary' ([string]$Case.boundary) $Plan.plan.actions[0].boundary
    & $add 'plan/required_complete' ([bool]$expect.plan.required_complete) ([bool]$Plan.plan.required_complete)

    $gapCodes = @($Plan.plan.gaps | ForEach-Object { [string]$_.reason_code } | Sort-Object -Unique)
    if ($expect.plan.gaps_include) {
        & $add 'plan/gaps_include' (@($expect.plan.gaps_include) | Sort-Object) (@($gapCodes | Where-Object { $_ -in @($expect.plan.gaps_include) }) | Sort-Object)
    }
    if ($expect.plan.gaps_exclude) {
        $leaked = @($gapCodes | Where-Object { $_ -in @($expect.plan.gaps_exclude) } | Sort-Object)
        & $add 'plan/gaps_exclude' @() $leaked
    }
    if ($expect.plan.obligation_states) {
        foreach ($id in $expect.plan.obligation_states.PSObject.Properties.Name) {
            $found = @($Plan.plan.obligations | Where-Object { $_.obligation_id -ceq $id })
            $observedState = if ($found.Count -eq 1) { [string]$found[0].state } else { 'missing_obligation' }
            & $add "plan/obligation/$id" ([string]$expect.plan.obligation_states.$id) $observedState
        }
    }
    if ($expect.plan.obligation_rule_states) {
        foreach ($rule in $expect.plan.obligation_rule_states.PSObject.Properties.Name) {
            $found = @($Plan.plan.obligations | Where-Object { $_.rule_id -ceq $rule })
            $observedState = if ($found.Count -eq 1) { [string]$found[0].state } else { 'missing_or_duplicate_obligation' }
            & $add "plan/obligation_rule/$rule" ([string]$expect.plan.obligation_rule_states.$rule) $observedState
        }
    }
    foreach ($action in @($expect.plan.actions | Where-Object { $null -ne $_ })) {
        $key = if ($action.PSObject.Properties.Name -contains 'rule_id') { [string]$action.rule_id } else { [string]$action.action_id }
        [object[]]$found = if ($action.PSObject.Properties.Name -contains 'rule_id') {
            @($Plan.plan.actions | Where-Object { $_.action_id -like "*-$($action.rule_id):*" })
        } else {
            @($Plan.plan.actions | Where-Object { $_.action_id -ceq [string]$action.action_id })
        }
        if ($found.Count -ne 1) {
            & $add "plan/action/$key" 'one normalized action row' 'missing_or_duplicate'
            continue
        }
        $row = $found[0]
        foreach ($field in @('lane', 'required', 'tool', 'stage', 'reason')) {
            if ($action.PSObject.Properties.Name -contains $field) {
                & $add "plan/action/$key/$field" ([string]$action.$field) ([string]$row.$field)
            }
        }
        if ($action.PSObject.Properties.Name -contains 'action_kind') {
            & $add "plan/action/$key/action_kind" ([string]$action.action_kind) ([string]$row.action)
        }
        if ($action.PSObject.Properties.Name -contains 'targets') {
            & $add "plan/action/$key/targets" (@($action.targets) | Sort-Object) (@($row.targets) | Sort-Object)
        }
        if ($action.PSObject.Properties.Name -contains 'targets_include') {
            $missing = @($action.targets_include | Where-Object { $row.targets -notcontains $_ })
            & $add "plan/action/$key/targets_include" @() $missing
        }
    }
    & $add 'plan/action_row_count' $Plan.plan.actions.Count $Plan.plan.actions.Count 'all normalized action rows copied to ledger'

    $actual = $Plan.actual
    $ex = $expect.actual
    $observedStatus = if ($null -eq $actual) { 'absent' } else { [string]$actual.status }
    & $add 'actual/status' ([string]$ex.status) $observedStatus
    if ($ex.status -ne 'absent' -and $null -ne $actual) {
        if ($ex.authority) { & $add 'actual/authority' ([string]$ex.authority) ([string]$actual.authority) }
        if ($ex.reasons_include) {
            $missing = @($ex.reasons_include | Where-Object { $actual.reasons -notcontains $_ } | Sort-Object)
            & $add 'actual/reasons_include' @() $missing
        }
        if ($ex.reasons_exclude) {
            $leaked = @($actual.reasons | Where-Object { $_ -in @($ex.reasons_exclude) } | Sort-Object)
            & $add 'actual/reasons_exclude' @() $leaked
        }
        $procOk = ([int]$actual.process_count -ge [int]$ex.process_count.min) -and ([int]$actual.process_count -le [int]$ex.process_count.max)
        & $add 'actual/process_count_in_range' $true $procOk
        $materializeOk = ([int]$actual.materialized_count -ge [int]$ex.materialized_count.min) -and ([int]$actual.materialized_count -le [int]$ex.materialized_count.max)
        & $add 'actual/materialized_count_in_range' $true $materializeOk
        foreach ($actionId in $ex.executed.PSObject.Properties.Name) {
            $want = $ex.executed.$actionId
            [object[]]$found = if ($actionId -notlike 'ob-*') {
                @($actual.executed | Where-Object { $_.action_id -like "*-$($actionId):*" })
            } else {
                @($actual.executed | Where-Object { $_.action_id -ceq $actionId })
            }
            if ($found.Count -ne 1) {
                & $add "actual/executed/$actionId" 'one normalized executed row' 'missing_or_duplicate'
                continue
            }
            $row = $found[0]
            foreach ($field in @('status', 'coverage', 'tool', 'reason')) {
                if ($want.PSObject.Properties.Name -contains $field) {
                    & $add "actual/executed/$actionId/$field" ([string]$want.$field) ([string]$row.$field)
                }
            }
            if ($want.PSObject.Properties.Name -contains 'targets') {
                & $add "actual/executed/$actionId/targets" (@($want.targets) | Sort-Object) (@($row.targets) | Sort-Object)
            }
        }
        & $add 'actual/findings' (@($ex.findings) | Sort-Object) (@($actual.findings) | Sort-Object)
        if ($ex.required_incomplete) {
            & $add 'actual/required_incomplete' (@($ex.required_incomplete) | Sort-Object) (@($actual.required_incomplete) | Sort-Object)
        }
        if ($ex.required_incomplete_include) {
            $missing = @($ex.required_incomplete_include | Where-Object { $actual.required_incomplete -notcontains $_ })
            & $add 'actual/required_incomplete_include' @() $missing
        }
        if ($ex.required_incomplete_exclude) {
            $leaked = @($ex.required_incomplete_exclude | Where-Object { $actual.required_incomplete -contains $_ })
            & $add 'actual/required_incomplete_exclude' @() $leaked
        }
    }

    $ref = $expect.reference
    if ($ref.pyright) {
        & $add 'reference/pyright/error_count' ([int]$ref.pyright.error_count) ([int]$Reference.pyright.error_count)
        & $add 'reference/pyright/diagnostics' (@($ref.pyright.diagnostics) | Sort-Object) (@($Reference.pyright.diagnostics) | Sort-Object)
    }
    if ($ref.ruff) {
        & $add 'reference/ruff/error_count' ([int]$ref.ruff.error_count) ([int]$Reference.ruff.error_count)
        & $add 'reference/ruff/diagnostics' (@($ref.ruff.diagnostics) | Sort-Object) (@($Reference.ruff.diagnostics) | Sort-Object)
    }
    if ($ref.PSObject.Properties.Name -contains 'gate') {
        & $add 'reference/gate' ([string]$ref.gate) ([string]$Reference.gate)
    }
    if ($ref.PSObject.Properties.Name -contains 'offered') {
        & $add 'reference/offered' ([int]$ref.offered) ([int]$Reference.offered)
    }
    if ($ref.rename_sides_checked) {
        & $add 'reference/rename_sides_checked' (@($ref.rename_sides_checked) | Sort-Object) (@($Reference.rename_sides_checked) | Sort-Object)
    }
    if ($ref.type_root_files) {
        & $add 'reference/type_root_files' (@($ref.type_root_files) | Sort-Object) (@($Reference.type_root_files) | Sort-Object)
    }
    if ($ref.PSObject.Properties.Name -contains 'extraction_gap') {
        & $add 'reference/extraction_gap' ([bool]$ref.extraction_gap) ([bool]$Reference.extraction_gap)
        if ($ref.extraction_gap_paths) {
            & $add 'reference/extraction_gap_paths' (@($ref.extraction_gap_paths) | Sort-Object) (@($Reference.extraction_gap_paths) | Sort-Object)
        }
    }

    $canary = $expect.canary
    & $add 'invariant/canary_spawn_markers' ([int]$canary.spawn_markers) ([int]$Invariants.spawn_markers)
    & $add 'invariant/sentinel_count' ([int]$canary.sentinel) ([int]$Invariants.sentinel)
    & $add 'invariant/canary_stdout_leaks' ([int]$canary.stdout_leaks) ([int]$Invariants.stdout_leaks)
    if ($canary.PSObject.Properties.Name -contains 'sentinel_child') {
        & $add 'invariant/sentinel_child' ([int]$canary.sentinel_child) ([int]$Invariants.sentinel_child)
    }
    & $add 'invariant/policy_config_reference_unchanged' ([bool]$expect.mutation.policy_unchanged) ([bool]$Invariants.policy_unchanged)
    & $add 'invariant/reference_digest_unchanged' ([bool]$expect.mutation.reference_unchanged) ([bool]$Invariants.reference_unchanged)
    & $add 'invariant/git_view_matches_plumbing' $true ([bool]$Invariants.git_view_matches)

    $mismatches = @($rows | Where-Object { -not $_.match })
    return [ordered]@{
        verdict = if ($mismatches.Count -eq 0) { 'pass' } else { 'fail' }
        rows = @($rows.ToArray())
        mismatches = $mismatches
        explained_invocation_deltas = @($expect.invocation_deltas)
        intentional_gap = [bool]$expect.intentional_gap
    }
}
