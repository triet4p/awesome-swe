# Deterministic pause/release barrier helpers for concurrent verification cases.
# Compiled by Windows' built-in .NET Framework C# compiler into caller scratch;
# no build tree, Cargo, or external toolchain is required at replay time.

$script:VerificationLauncherDir = $PSScriptRoot

function Escape-CSharpLiteral {
    param([Parameter(Mandatory = $true)][string]$Value)
    return $Value.Replace('\', '\\').Replace('"', '\"')
}

function New-RuffBarrierWrapper {
    param(
        [Parameter(Mandatory = $true)][string]$BarrierDir,
        [Parameter(Mandatory = $true)][string]$RealRuff,
        [Parameter(Mandatory = $true)][string]$ToolRoot,
        [Parameter(Mandatory = $true)][string]$TemplatePath
    )
    $windir = [System.Environment]::GetEnvironmentVariable('WINDIR')
    $ps5 = Join-Path $windir 'System32\WindowsPowerShell\v1.0\powershell.exe'
    if (-not (Test-Path -LiteralPath $ps5 -PathType Leaf)) {
        throw 'Windows PowerShell 5.1 compiler required for ruff barrier is unavailable'
    }
    New-Item -ItemType Directory -Path $BarrierDir -Force | Out-Null
    New-Item -ItemType Directory -Path $ToolRoot -Force | Out-Null
    $source = Get-Content -LiteralPath $TemplatePath -Raw
    $source = $source.Replace('__BARRIER_DIR__', (Escape-CSharpLiteral -Value $BarrierDir))
    $source = $source.Replace('__REAL_RUFF__', (Escape-CSharpLiteral -Value $RealRuff))
    $sourcePath = Join-Path $BarrierDir 'ruff-barrier.cs'
    $exePath = Join-Path $ToolRoot 'ruff.exe'
    $existing = (Test-Path -LiteralPath $sourcePath -PathType Leaf) -and (Test-Path -LiteralPath $exePath -PathType Leaf) -and
        ([System.IO.File]::ReadAllText($sourcePath) -ceq $source)
    if (-not $existing) {
        Write-Utf8NoBom -Path $sourcePath -Text $source
        $compile = "Add-Type -TypeDefinition ([System.IO.File]::ReadAllText('$sourcePath')) -OutputAssembly '$exePath' -OutputType ConsoleApplication"
        $call = Invoke-Captured -Executable $ps5 -Arguments @('-NoProfile', '-NonInteractive', '-Command', $compile)
        if ($call.exit -ne 0 -or -not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
            throw "ruff barrier compile failed: $($call.stderr.Trim())"
        }
    }
    return [pscustomobject]@{
        plain = $exePath
        canonical = ConvertTo-CanonicalPath -Path $exePath
        digest = Get-Sha256Hex -Path $exePath
    }
}

function Arm-VerificationBarrier {
    param([Parameter(Mandatory = $true)][string]$BarrierDir)
    Write-Utf8NoBom -Path (Join-Path $BarrierDir 'arm-pause') -Text 'arm'
}

function Wait-VerificationBarrierArmed {
    param([Parameter(Mandatory = $true)][string]$BarrierDir, [int]$TimeoutSeconds = 35)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while ([DateTime]::UtcNow -lt $deadline) {
        $armed = Get-ChildItem -LiteralPath $BarrierDir -File -Filter 'armed-*.flag' -ErrorAction SilentlyContinue | Sort-Object Name | Select-Object -First 1
        if ($null -ne $armed) {
            return [int](($armed.BaseName -replace '^armed-', '') -replace '\.flag$', '')
        }
        Start-Sleep -Milliseconds 10
    }
    throw "ruff barrier did not pause within ${TimeoutSeconds}s"
}

function Release-VerificationBarrier {
    param([Parameter(Mandatory = $true)][string]$BarrierDir, [int]$Sequence = 1)
    Write-Utf8NoBom -Path (Join-Path $BarrierDir "release-$Sequence") -Text 'release'
}

function Stop-VerificationCliAsync {
    param($Handle)
    if ($null -eq $Handle) { return $null }
    try { if (-not $Handle.proc.HasExited) { $Handle.proc.Kill($true) } } catch { }
    try { $null = $Handle.proc.WaitForExit(5000) } catch { }
    $stdout = ''
    $stderr = ''
    try { $stdout = $Handle.outTask.GetAwaiter().GetResult() } catch { }
    try { $stderr = $Handle.errTask.GetAwaiter().GetResult() } catch { }
    return [pscustomobject]@{
        exit = $(if ($Handle.proc.HasExited) { $Handle.proc.ExitCode } else { -1 })
        stdout = $stdout
        stderr = $stderr
        report = $null
        pid = $Handle.proc.Id
    }
}
function Get-MeasuredTotals {
    param([object[]]$Calls, [object[]]$Provenance)
    $proc = 0
    $materialized = 0
    foreach ($call in $Calls) {
        if ($call -and $call.report -and $call.report.actual) {
            $proc += [int]$call.report.actual.process_count
            $materialized += [int]$call.report.actual.materialized_count
        }
    }
    $invoked = 0
    foreach ($p in $Provenance) { if ($p) { $invoked += [int]$p.invoked_processes } }
    $exits = @($Calls | Where-Object { $null -ne $_ } | ForEach-Object { [int]$_.exit } | Sort-Object -Descending)
    return [ordered]@{
        exit = $(if ($exits.Count -gt 0) { [int]$exits[0] } else { -1 })
        origin = (@($Provenance | ForEach-Object { if ($_) { [string]$_.origin } else { '<none>' } }) -join '+')
        invoked_processes = $invoked
        process_count = $proc
        materialized_count = $materialized
    }
}

function Invoke-VerificationPair {
    param(
        [Parameter(Mandatory = $true)][string]$Binary,
        [Parameter(Mandatory = $true)][string]$Repo,
        [Parameter(Mandatory = $true)][string]$BaseOid,
        [Parameter(Mandatory = $true)][string]$HeadOid,
        [Parameter(Mandatory = $true)][string]$Boundary,
        [Parameter(Mandatory = $true)][string]$GrantPath,
        [Parameter(Mandatory = $true)][string]$StateRoot,
        [Parameter(Mandatory = $true)][string]$BarrierDir,
        [Parameter(Mandatory = $true)][hashtable]$EnvMap
    )
    $cliArgs = @('plan', '--root', $Repo, '--base', $BaseOid, '--head', $HeadOid, '--boundary', $Boundary,
        '--json', '--execute', '--runner-spec', $GrantPath, '--verification-state', $StateRoot)
    $rows = New-Object 'System.Collections.Generic.List[object]'
    $add = { param([string]$Id, $Expected, $Observed)
        $rows.Add((New-VerificationRow -RowId "pair/$Id" -Expected $Expected -Observed $Observed)) }
    $a = $null
    $b = $null
    $aResult = $null
    $bResult = $null
    try {
        Arm-VerificationBarrier -BarrierDir $BarrierDir
        $a = Start-VerificationCliAsync -Executable $Binary -Arguments $cliArgs -WorkingDirectory $Repo -Environment $EnvMap
        $seq = Wait-VerificationBarrierArmed -BarrierDir $BarrierDir -TimeoutSeconds 35
        if ($a.proc.HasExited) { throw 'multi-process handshake failed: owner exited while verification barrier was held' }
        $b = Start-VerificationCliAsync -Executable $Binary -Arguments $cliArgs -WorkingDirectory $Repo -Environment $EnvMap
        $bResult = Wait-VerificationCliAsync -Handle $b -TimeoutSeconds 60
        Release-VerificationBarrier -BarrierDir $BarrierDir -Sequence $seq
        $aResult = Wait-VerificationCliAsync -Handle $a -TimeoutSeconds 60
    } finally {
        if ($null -ne $b -and $null -eq $bResult) { $bResult = Stop-VerificationCliAsync -Handle $b }
        if ($null -ne $a -and $null -eq $aResult) { $aResult = Stop-VerificationCliAsync -Handle $a }
    }
    $pa = Get-CfgProvenance -Report $aResult.report
    $pb = Get-CfgProvenance -Report $bResult.report
    $measured = $null
    if ($null -eq $pa -or $null -eq $pb) {
        & $add 'cfg002_provenance' 'one provenance row per process' 'missing_or_duplicate'
    } else {
        $origins = @($pa.origin, $pb.origin) | Sort-Object
        $invoked = [int]$pa.invoked_processes + [int]$pb.invoked_processes
        $ranCount = @($origins | Where-Object { $_ -eq 'ran' }).Count
        $spawnEquivalents = @($origins | Where-Object { $_ -in @('miss_gap', 'reused') }).Count
        & $add 'one_owner_origin' 1 $ranCount
        & $add 'one_dependent_consumer' 1 $spawnEquivalents
        & $add 'single_spawn_equivalent' $true ($invoked -ge 1 -and $invoked -le 3)
        & $add 'no_false_pass' $true ($aResult.report.actual.authority -ceq 'execution_shadow_only' -and $bResult.report.actual.authority -ceq 'execution_shadow_only')
        & $add 'findings_equal' (@($aResult.report.actual.findings) | Sort-Object) (@($bResult.report.actual.findings) | Sort-Object)
        $c = Invoke-VerificationCli -Binary $Binary -Repo $Repo -BaseOid $BaseOid -HeadOid $HeadOid -Boundary $Boundary -GrantPath $GrantPath -StateRoot $StateRoot -EnvMap $EnvMap -Execute -StateOptIn -Json
        $pc = Get-CfgProvenance -Report $c.report
        $recordFile = Get-ChildItem -LiteralPath (Join-Path $StateRoot 'records/v1') -File -Filter '*.json' | Sort-Object Name | Select-Object -First 1
        $record = if ($recordFile) { Get-Content -LiteralPath $recordFile.FullName -Raw | ConvertFrom-Json } else { $null }
        & $add 'sequential_reuse_origin' 'reused' $(if ($pc) { [string]$pc.origin } else { '<none>' })
        & $add 'sequential_reuse_no_invoke' 0 $(if ($pc) { [int]$pc.invoked_processes } else { -1 })
        & $add 'sequential_reuse_matches_published_record' $true ($null -ne $record -and $null -ne $pc -and $pc.identity_hash -ceq [string]$record.body.identity_lookup_hash -and $pc.record_digest -ceq [string]$record.record_digest)
        $measured = Get-MeasuredTotals -Calls @($aResult, $bResult, $c) -Provenance @($pa, $pb, $pc)
        $measured['original_run_ref'] = $pc.original_run_ref
        $measured['identity_hash'] = $pc.identity_hash
        $measured['record_digest'] = $pc.record_digest
    }
    return [pscustomobject]@{ rows = @($rows.ToArray()); measured = $measured }
}

function Invoke-VerificationLate {
    param(
        [Parameter(Mandatory = $true)][string]$Binary,
        [Parameter(Mandatory = $true)][string]$Repo,
        [Parameter(Mandatory = $true)][string]$BaseOid,
        [Parameter(Mandatory = $true)][string]$HeadOid,
        [Parameter(Mandatory = $true)][string]$Boundary,
        [Parameter(Mandatory = $true)][string]$GrantPath,
        [Parameter(Mandatory = $true)][string]$StateRoot,
        [Parameter(Mandatory = $true)][string]$BarrierDir,
        [Parameter(Mandatory = $true)][hashtable]$EnvMap,
        [Parameter(Mandatory = $true)][string]$FaultTool,
        [Parameter(Mandatory = $true)][string]$SeedRecordDigest
    )
    $cliArgs = @('plan', '--root', $Repo, '--base', $BaseOid, '--head', $HeadOid, '--boundary', $Boundary,
        '--json', '--execute', '--runner-spec', $GrantPath, '--verification-state', $StateRoot)
    $rows = New-Object 'System.Collections.Generic.List[object]'
    $add = { param([string]$Id, $Expected, $Observed)
        $rows.Add((New-VerificationRow -RowId "late/$Id" -Expected $Expected -Observed $Observed)) }
    $seededRecords = @()
    $recordDir = Join-Path $StateRoot 'records/v1'
    if (Test-Path -LiteralPath $recordDir -PathType Container) {
        $seededRecords = @(Get-ChildItem -LiteralPath $recordDir -File -Filter '*.json' | ForEach-Object {
            [pscustomobject]@{ name = $_.Name; bytes = [System.IO.File]::ReadAllBytes($_.FullName) }
        })
    }
    if ($seededRecords.Count -eq 0) { throw 'late handshake requires a seeded valid record' }
    Remove-Item -LiteralPath $StateRoot -Recurse -Force
    New-Item -ItemType Directory -Path $StateRoot -Force | Out-Null
    $a = $null
    $aResult = $null
    try {
        Arm-VerificationBarrier -BarrierDir $BarrierDir
        $a = Start-VerificationCliAsync -Executable $Binary -Arguments $cliArgs -WorkingDirectory $Repo -Environment $EnvMap
        $seq = Wait-VerificationBarrierArmed -BarrierDir $BarrierDir -TimeoutSeconds 35
        if ($a.proc.HasExited) { throw 'late handshake failed: owner exited while verification barrier was held' }
        $leaseFile = Get-ChildItem -LiteralPath (Join-Path $StateRoot 'leases/v1') -File -Filter '*.json' | Sort-Object Name | Select-Object -First 1
        if ($null -eq $leaseFile) { throw 'late handshake failed: no active lease while verification barrier was held' }
        $leaseState = Get-Content -LiteralPath $leaseFile.FullName -Raw | ConvertFrom-Json
        $lease = [pscustomobject]@{ path = $leaseFile.FullName; stem = [System.IO.Path]::GetFileNameWithoutExtension($leaseFile.Name); generation = [int]$leaseState.generation }
        $takeoverRecords = Join-Path $StateRoot 'records/v1'
        New-Item -ItemType Directory -Path $takeoverRecords -Force | Out-Null
        foreach ($record in $seededRecords) { [System.IO.File]::WriteAllBytes((Join-Path $takeoverRecords $record.name), $record.bytes) }
        $fenced = Set-VerificationFence -Lease $lease -StateRoot $StateRoot
        Release-VerificationBarrier -BarrierDir $BarrierDir -Sequence $seq
        $aResult = Wait-VerificationCliAsync -Handle $a -TimeoutSeconds 60
    } finally {
        if ($null -ne $a -and $null -eq $aResult) { $aResult = Stop-VerificationCliAsync -Handle $a }
    }
    $fencedGeneration = [int]$fenced.generation
    $afterText = Invoke-FaultTool -ToolPath $FaultTool -Arguments @('-Action', 'lease-generation', '-StateRoot', $StateRoot)
    $generationAfter = [int][regex]::Match([string]$afterText, '(?m)^GENERATION=(\d+)').Groups[1].Value
    $tokenAfter = [regex]::Match([string]$afterText, '(?m)^TOKEN=(.+)$').Groups[1].Value.Trim()
    & $add 'stale_generation_not_downgraded' $fencedGeneration $generationAfter
    & $add 'takeover_token_preserved' 'owner-takeover-fence' $tokenAfter
    & $add 'owner_no_false_pass' $true ($aResult.report.actual.authority -ceq 'execution_shadow_only')
    $pa = Get-CfgProvenance -Report $aResult.report
    & $add 'owner_did_not_reuse' $true ($null -ne $pa -and $pa.origin -ne 'reused')
    $c = Invoke-VerificationCli -Binary $Binary -Repo $Repo -BaseOid $BaseOid -HeadOid $HeadOid -Boundary $Boundary -GrantPath $GrantPath -StateRoot $StateRoot -EnvMap $EnvMap -Execute -StateOptIn -Json
    $pc = Get-CfgProvenance -Report $c.report
    & $add 'newer_record_reused' 'reused' $(if ($pc) { [string]$pc.origin } else { '<none>' })
    & $add 'newer_record_no_invoke' 0 $(if ($pc) { [int]$pc.invoked_processes } else { -1 })
    & $add 'newer_record_matches_seed' $SeedRecordDigest $(if ($pc) { [string]$pc.record_digest } else { '<none>' })
    $measured = Get-MeasuredTotals -Calls @($aResult, $c) -Provenance @($pa, $pc)
    $measured['original_run_ref'] = $pc.original_run_ref
    $measured['identity_hash'] = $pc.identity_hash
    $measured['record_digest'] = $pc.record_digest
    return [pscustomobject]@{ rows = @($rows.ToArray()); measured = $measured }
}
