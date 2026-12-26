function Get-FileSha256 {
    param([Parameter(Mandatory = $true)][string]$Path)
    $stream = [System.IO.File]::OpenRead($Path)
    $hasher = [System.Security.Cryptography.SHA256]::Create()
    try {
        return [BitConverter]::ToString($hasher.ComputeHash($stream)).Replace('-', '').ToLowerInvariant()
    } finally {
        $hasher.Dispose()
        $stream.Dispose()
    }
}

function Get-SourceEvidence {
    param([string[]]$Paths)
    $evidence = New-Object 'System.Collections.Generic.List[object]'
    foreach ($relative in $Paths) {
        if ($script:SourceEvidenceCache.ContainsKey($relative)) {
            $evidence.Add($script:SourceEvidenceCache[$relative])
            continue
        }

        $source = Get-RepoPath $relative
        if (-not (Test-Path -LiteralPath $source)) {
            $item = [ordered]@{ path = $relative; tree_sha256 = $null; files = @(); missing = $true }
            $script:SourceEvidenceCache[$relative] = $item
            $evidence.Add($item)
            continue
        }
        $files = if (Test-Path -LiteralPath $source -PathType Container) {
            @(Get-ChildItem -LiteralPath $source -File -Recurse -Force | Sort-Object FullName)
        } else {
            ,(Get-Item -LiteralPath $source)
        }
        $entries = New-Object 'System.Collections.Generic.List[object]'
        foreach ($file in $files) {
            $path = $file.FullName.Substring($repoRoot.Length + 1).Replace('\', '/')
            $digest = Get-FileSha256 -Path $file.FullName
            $entries.Add([pscustomobject]@{ path = $path; sha256 = $digest })
        }
        $canonical = (@($entries.ToArray() | ForEach-Object { $_.path + "`t" + $_.sha256 }) -join "`n")
        $sha = [System.Security.Cryptography.SHA256]::Create()
        try {
            $treeDigest = [BitConverter]::ToString($sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($canonical))).Replace('-', '').ToLowerInvariant()
        } finally {
            $sha.Dispose()
        }
        $item = [ordered]@{ path = $relative; tree_sha256 = $treeDigest; files = $entries.ToArray(); missing = $false }
        $script:SourceEvidenceCache[$relative] = $item
        $evidence.Add($item)
    }
    return $evidence.ToArray()
}

function Get-RuffDirectResult {
    param(
        [AllowNull()][string]$Output,
        [AllowNull()][object]$Exit
    )

    $parsedFindings = @()
    $jsonParsed = $false
    if (-not [string]::IsNullOrWhiteSpace($Output)) {
        $jsonText = $Output.Trim()
        if ($jsonText.Length -gt 0 -and $jsonText[0] -eq '[') {
            try {
                $ruffJson = $jsonText | ConvertFrom-Json -ErrorAction Stop
                $ruffItems = @($ruffJson)
                $parsedFindings = @($ruffItems | ForEach-Object { $_.code })
                $jsonParsed = $true
            } catch { }
        }
    }

    $runCompleted = ($null -ne $Exit -and [int]$Exit -in @(0, 1) -and $jsonParsed)
    return [pscustomobject][ordered]@{
        parsed_findings = @($parsedFindings)
        run_completed = $runCompleted
    }
}

function Format-DoctorCaseSummary {
    param([object]$Case, [string]$LedgerPath)

    $observedExit = if ($null -eq $Case.observed_exit) { 'null' } else { [string]$Case.observed_exit }
    if ($null -eq $Case.expectation_met) {
        $reason = if (-not [string]::IsNullOrWhiteSpace([string]$Case.note)) { [string]$Case.note } elseif ($Case.facts -and $Case.facts.reason) { [string]$Case.facts.reason } else { 'No doctor measurement reason was recorded.' }
        return ('DOCTOR-REPLAY STATUS=UNMEASURED EXPECTATION_MET=null OBSERVED_EXIT={0} REASON="{1}" LEDGER={2}' -f $observedExit, $reason, $LedgerPath)
    }

    $expectation = if ($Case.expectation_met) { 'true' } else { 'false' }
    $version = if ($Case.facts -and $Case.facts.wrong_ruff -and $Case.facts.wrong_ruff.version) { [string]$Case.facts.wrong_ruff.version } else { 'unknown' }
    $sha256 = if ($Case.facts -and $Case.facts.wrong_ruff -and $Case.facts.wrong_ruff.sha256) { [string]$Case.facts.wrong_ruff.sha256 } else { 'unknown' }
    return ('DOCTOR-REPLAY STATUS=MEASURED EXPECTATION_MET={0} OBSERVED_EXIT={1} RUFF_VERSION="{2}" RUFF_SHA256={3} LEDGER={4}' -f $expectation, $observedExit, $version, $sha256, $LedgerPath)
}

function Get-AuditPolicyFileAtBase {
    param([string]$RepositoryPath, [string]$BaseOid)
    if ($null -eq $script:AuditPolicyProbeCache) { $script:AuditPolicyProbeCache = @{} }
    $cacheKey = "$RepositoryPath|$BaseOid"
    if ($script:AuditPolicyProbeCache.ContainsKey($cacheKey)) {
        return $script:AuditPolicyProbeCache[$cacheKey]
    }

    $baseCommitRef = "${BaseOid}^{commit}"
    $baseCommitCall = Invoke-Recorded -Label 'audit-policy-base-commit' -Executable $script:GitPath -Arguments @('cat-file', '-e', $baseCommitRef) -WorkingDirectory $RepositoryPath
    $fileRef = "${BaseOid}:.swe/policy.toml"
    $fileCall = Invoke-Recorded -Label 'audit-policy-file-at-base' -Executable $script:GitPath -Arguments @('show', $fileRef) -WorkingDirectory $RepositoryPath
    $fileState = if ($baseCommitCall.exit -eq 0 -and $fileCall.exit -eq 0) {
        'present'
    } elseif ($baseCommitCall.exit -eq 0 -and $fileCall.exit -eq 128) {
        'absent'
    } else {
        'unknown'
    }
    $probe = [pscustomobject][ordered]@{
        base_oid = $BaseOid
        file_ref = $fileRef
        base_commit_call_id = $baseCommitCall.call_id
        base_commit_exit = $baseCommitCall.exit
        show_call_id = $fileCall.call_id
        show_exit = $fileCall.exit
        file_state = $fileState
    }
    $script:AuditPolicyProbeCache[$cacheKey] = $probe
    return $probe
}

function Get-CaseProvenance {
    param([string]$Id, [object]$BaseOid, [object]$HeadOid, [object]$ScopeOid, [string]$FixtureRepoPath)
    $consumerId = 'C2'
    $consumer = 'CLI/JSON consumer; command result only'
    $policySource = 'No Git policy binding; executable and command are recorded in the command ledger.'
    $fixturePaths = @()
    $generatedFixture = 'none'
    $authority = 'Machine observation only; no reviewer or operator disposition is inferred.'
    $policyProbe = $null

    switch -Regex ($Id) {
        '^CHK-PY-GREEN$' {
            $fixturePaths = @('fixtures/SUP-001/base/sample.py', 'fixtures/SUP-001/green/sample.py')
            $policySource = 'SUP-001, SUP-003, CFG-002 and aw-swe.lock generated from the selected v1.0.4 binary and committed at B.'
            break
        }
        '^(CHK-PY-RED|CHK-PY-NORUFF|RUFF-RED-DIRECT)$' {
            $fixturePaths = @('fixtures/SUP-001/base/sample.py', 'fixtures/SUP-001/red/sample.py')
            $policySource = 'SUP-001, SUP-003, CFG-002 and aw-swe.lock generated from the selected v1.0.4 binary and committed at B.'
            break
        }
        '^(CHK-PLAIN-NOPYTHON|CHK-PROTECTED-NOPYTHON|GO-ONLY-CATALOG)$' {
            $fixturePaths = @('fixtures/baseline-replay/go-only/base/main.go', 'fixtures/baseline-replay/go-only/head/main.go')
            $policySource = 'SUP-001, SUP-003, CFG-002 and aw-swe.lock generated from the selected v1.0.4 binary and committed at B.'
            break
        }
        '^(PRE-CATALOG-HEAD-INIT|CHK-PROTECTED-PRECATALOG)$' {
            $fixturePaths = @('fixtures/baseline-replay/pre-catalog/base/sample.py', 'fixtures/baseline-replay/pre-catalog/head/sample.py')
            $policySource = 'B intentionally has no applicable catalog record; H receives the v1.0.4 embedded records and lock.'
            break
        }
        '^AUDIT-(UNDEFINED|CHECK-BEFORE|CHECK-AFTER)$' {
            $fixturePaths = @('fixtures/baseline-replay/audit-undefined/base/sample.py', 'fixtures/baseline-replay/audit-undefined/head/sample.py')
            $policyProbe = Get-AuditPolicyFileAtBase -RepositoryPath $FixtureRepoPath -BaseOid $BaseOid
            $policySource = "At B=$BaseOid, git show $($policyProbe.file_ref) observed file_state=$($policyProbe.file_state) (base commit exit $($policyProbe.base_commit_exit), show exit $($policyProbe.show_exit)); audit metric reasons are retained in the command output and case facts."
            break
        }
        '^SCOPE-' {
            $consumer = 'C2 caller; scope report is not a reviewer disposition'
            $policySource = if ($ScopeOid) { "Synthetic scope manifest at approved S=$ScopeOid; plan path and allow/forbid are recorded in the scope-init command." } else { 'Synthetic plan and path set; scope-init creates the manifest in the disposable repository.' }
            $fixturePaths = @('tools/replay-baseline.ps1')
            $generatedFixture = 'Disposable plan.md, app/main.txt, vendor/.keep, and scope Git pair generated by the runner.'
            break
        }
        '^RECEIPT-' {
            $consumerId = 'C4'
            $consumer = 'Caller/reviewer/operator receipt consumer; this case exercises candidate phase only.'
            $policySource = if ($ScopeOid) { "Synthetic caller fixture context binds base, head and approved scope S=$ScopeOid; it grants no real review/checkpoint authority." } else { 'No receipt context is supplied for unrun review/checkpoint phases.' }
            $fixturePaths = @('tools/replay-baseline.ps1')
            $generatedFixture = 'Context and receipt bytes are emitted into the assigned evidence output directory.'
            $authority = 'Candidate-phase fixture only; no reviewer/operator authority or disposition is created.'
            break
        }
        '^CATALOG-' {
            $policySource = 'Catalog source is embedded in the selected aw-swe 1.0.4 binary; destination and report are scratch-only.'
            break
        }
        '^(pilot-(green|red)-CATALOG-INIT|AUDIT-CATALOG-INIT)$' {
            $policySource = 'Catalog source is embedded in the selected aw-swe 1.0.4 binary; command ledger records IDs and output.'
            break
        }
        '^DOCTOR-REPLAY$' {
            $consumerId = 'C3'
            $consumer = 'Catalog/rule author using local doctor replay; not a downstream check verdict.'
            $fixturePaths = @('fixtures')
            $policySource = 'Full embedded v1.0.4 rule catalog and aw-swe.lock generated in the scratch catalog; doctor reads copied fixture trees.'
            break
        }
        '^(DOCTOR-COVERAGE|COVERAGE-CATALOG-INIT)$' {
            $consumerId = 'C3'
            $consumer = 'Catalog/rule author reading coverage rows; never a downstream consumer verdict.'
            $fixturePaths = @('fixtures/SUP-001/base/sample.py', 'fixtures/SUP-001/red/sample.py')
            $policySource = 'Full embedded v1.0.4 catalog at B; no language-floor policy is declared in this scratch repo, so empty rows are not coverage evidence.'
            break
        }
        '^PLUGIN-LOCAL-001-003$' {
            $consumerId = 'C5'
            $consumer = 'Plugin author using plugin test on the trusted local sample.'
            $fixturePaths = @('plugins/acme-tools')
            $policySource = 'The scratch copy uses plugins/acme-tools/plugin.toml and its declared local rule records.'
            $authority = 'Trusted sample plugin only; no network isolation is claimed.'
            break
        }
        '^PLUGIN-ENV-SENTINEL$' {
            $consumerId = 'C5'
            $consumer = 'Plugin author; environment allowlist sentinel probe.'
            $fixturePaths = @('plugins/acme-tools/template-v1')
            $policySource = 'Frozen protocol-v1 template manifest and rule; only a scratch copy is instrumented to exit if the sentinel is visible.'
            $generatedFixture = 'The probe code runs in scratch and reads one environment name only; no network call.'
            $authority = 'Trusted scratch-only protocol probe; sentinel value is fake and recorded only by SHA-256.'
            break
        }
        '^SKILLS-' {
            $consumerId = 'C6'
            $consumer = 'User/operator of the skills home and install marker.'
            $policySource = 'Default skills bundle embedded in the selected v1.0.4 binary; status reads only the isolated marker inventory.'
            $authority = 'Install/status are confined to a temporary scratch HOME/USERPROFILE.'
            break
        }
        '^CHK-GATE-' {
            $policySource = 'gates.toml is committed at B; command argv is recorded exactly; no other rule record is needed for the Go-only pair.'
            $fixturePaths = @('tools/replay-baseline.ps1')
            $generatedFixture = 'main.go and gates.toml generated in scratch; the only passing/failing program is cmd.exe exit.'
            $authority = 'Gate child uses v1 env_clear allowlist; host has no OS-level network isolation. Only inert local cmd.exe exit cases run.'
            break
        }
        '^WRONG-RUFF-VERSION$' {
            $consumerId = 'C3'
            $consumer = 'Catalog/doctor author verifying the distinct Ruff needed by the CFG-002 replay precondition.'
            $policySource = 'The executable/version is supplied through AW_SWE_TEST_WRONG_RUFF; applicable minimum remains the aw-swe.lock at B.'
            break
        }
        '^(BINARY-VERSION|RUFF-VERSION)$' {
            $consumer = 'Owner/CLI consumer binding the selected executable or verifier tool identity.'
            $policySource = 'Tool identity probe; Ruff minimum is recorded in the exact catalog lock used at each applicable B.'
            break
        }
    }

    return [ordered]@{
        consumer_id = $consumerId
        consumer = $consumer
        policy_source = $policySource
        policy_ref_oid = if ($ScopeOid) { $ScopeOid } else { $BaseOid }
        refs = [ordered]@{ base_oid = $BaseOid; head_oid = $HeadOid; approved_scope_oid = $ScopeOid }
        fixture_sources = @(Get-SourceEvidence $fixturePaths)
        policy_probe = $policyProbe
        generated_fixture = $generatedFixture
        authority = $authority
        workload = 'Windows x64 owner; scratch Git fixtures with fixed SHA-1, identity and dates; exact process command is in the linked command record.'
    }
}

function Invoke-WithAllowlistedProcessEnvironment {
    param(
        [string]$Label,
        [string]$Executable,
        [string[]]$Arguments,
        [string]$WorkingDirectory,
        [string]$Profile,
        [string[]]$PathEntries,
        [string]$HomePath,
        [switch]$EnablePython
    )
    $processVariables = [System.Environment]::GetEnvironmentVariables('Process')
    $saved = @{}
    foreach ($name in $processVariables.Keys) { $saved[[string]$name] = [string]$processVariables[$name] }
    $priorProfile = $script:ActiveEnvironmentProfile
    $systemRoot = $script:SystemRoot
    $homePaths = @(
        $HomePath,
        (Join-Path $HomePath 'AppData/Roaming'),
        (Join-Path $HomePath 'AppData/Local'),
        (Join-Path $HomePath 'Temp')
    )
    foreach ($path in $homePaths) { New-Item -ItemType Directory -Path $path -Force | Out-Null }

    try {
        foreach ($name in $processVariables.Keys) { [System.Environment]::SetEnvironmentVariable([string]$name, $null, 'Process') }
        $allow = @{
            SystemRoot = $systemRoot
            WINDIR = $systemRoot
            COMSPEC = Join-Path $systemRoot 'System32/cmd.exe'
            PATHEXT = '.COM;.EXE;.BAT;.CMD'
            PATH = ($PathEntries -join [System.IO.Path]::PathSeparator)
            HOME = $HomePath
            USERPROFILE = $HomePath
            APPDATA = Join-Path $HomePath 'AppData/Roaming'
            LOCALAPPDATA = Join-Path $HomePath 'AppData/Local'
            TEMP = Join-Path $HomePath 'Temp'
            TMP = Join-Path $HomePath 'Temp'
            GIT_CONFIG_NOSYSTEM = '1'
            GIT_CONFIG_GLOBAL = $script:EmptyGlobalConfig
            GIT_TERMINAL_PROMPT = '0'
        }
        if ($EnablePython) {
            $allow['PYTHONNOUSERSITE'] = '1'
            $allow['PYTHONDONTWRITEBYTECODE'] = '1'
        }
        foreach ($name in $allow.Keys) { [System.Environment]::SetEnvironmentVariable($name, [string]$allow[$name], 'Process') }
        $script:ActiveEnvironmentProfile = $Profile
        return Invoke-Recorded -Label $Label -Executable $Executable -Arguments $Arguments -WorkingDirectory $WorkingDirectory
    } finally {
        $current = [System.Environment]::GetEnvironmentVariables('Process')
        foreach ($name in $current.Keys) { [System.Environment]::SetEnvironmentVariable([string]$name, $null, 'Process') }
        Restore-ProcessEnvironment $saved
        $script:ActiveEnvironmentProfile = $priorProfile
    }
}
