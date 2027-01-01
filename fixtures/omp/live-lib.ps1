# Live OMP acceptance helpers for the canonical launcher.
# All writes stay under the caller scratch root: profiles, fixtures, installer
# targets and probe metadata sinks are fixture-owned. Raw stdout/stderr and
# transcripts are never persisted in the report.

$script:ProbeName = 'live-probe.ts'
$script:FixturePrompt = 'Refresh the service token flow for this fixture and summarize the change.'

function ConvertTo-FilteredObserverRecord {
    param([Parameter(Mandatory = $true)]$InputObject)
    $record = [ordered]@{}
    foreach ($key in @(
            'status', 'outcome', 'reason', 'installed', 'loaded', 'handshake', 'view',
            'session_id', 'actor_id', 'actor_kind', 'actor_name', 'actor_depth',
            'event_count', 'conflict_count', 'caller_bound_event_count',
            'head_oid', 'index_oid', 'entry_count', 'entries_sha256'
        )) {
        $property = $InputObject.PSObject.Properties[$key]
        if ($null -ne $property -and $null -ne $property.Value) { $record[$key] = $property.Value }
    }
    $capsProperty = $InputObject.PSObject.Properties['capabilities']
    if ($null -ne $capsProperty -and $null -ne $capsProperty.Value) {
        $caps = [ordered]@{}
        foreach ($name in $capsProperty.Value.PSObject.Properties.Name) {
            $value = $capsProperty.Value.$name
            $caps[$name] = [ordered]@{ state = [string]$value.state; reason = [string]$value.reason }
        }
        $record['capabilities'] = $caps
    }
    return $record
}

function Start-OmpRpcSession {
    param(
        [Parameter(Mandatory = $true)][string]$OmpPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ProfileDir,
        [string]$ObserverBinary = '',
        [string]$ObserverRoot = '',
        [string[]]$ExtraArguments = @(),
        [hashtable]$ExtraEnvironment = @{}
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $OmpPath
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
    $psi.StandardErrorEncoding = [System.Text.UTF8Encoding]::new($false)
    $psi.WorkingDirectory = $FixtureRoot
    foreach ($argument in @('--no-session', '--no-rules', '--no-context-files', '--no-skills') + $ExtraArguments + @('--cwd', $FixtureRoot)) {
        $psi.ArgumentList.Add([string]$argument)
    }
    foreach ($key in @($psi.Environment.Keys)) {
        if ($key -like 'GIT_*' -or $key -like 'AW_SWE_*') { [void]$psi.Environment.Remove($key) }
    }
    $psi.Environment['PI_CODING_AGENT_DIR'] = $ProfileDir
    if ($ObserverBinary) { $psi.Environment['AW_SWE_OBSERVER_BINARY'] = $ObserverBinary }
    if ($ObserverRoot) { $psi.Environment['AW_SWE_OBSERVER_ROOT'] = $ObserverRoot }
    foreach ($entry in $ExtraEnvironment.GetEnumerator()) {
        $psi.Environment[[string]$entry.Key] = [string]$entry.Value
    }
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $psi
    [void]$process.Start()
    return @{
        Process = $process
        OutTask = $process.StandardOutput.ReadLineAsync()
        ErrTask = $process.StandardError.ReadLineAsync()
        OutLines = [System.Collections.Generic.List[string]]::new()
        ErrLines = [System.Collections.Generic.List[string]]::new()
        Frames = [System.Collections.Generic.List[object]]::new()
        ObserverRecords = [System.Collections.Generic.List[object]]::new()
        OutClosed = $false
        ErrClosed = $false
        StartedUtc = [DateTime]::UtcNow
        CommandId = 0
    }
}

function Update-OmpRpcSession {
    param(
        [Parameter(Mandatory = $true)]$Session,
        [int]$WaitMs = 50,
        [scriptblock]$Until = $null
    )
    $deadline = [DateTime]::UtcNow.AddMilliseconds($WaitMs)
    while ($true) {
        if (-not $Session.OutClosed -and $Session.OutTask.IsCompleted) {
            try {
                $line = $Session.OutTask.Result
                if ($null -eq $line) {
                    $Session.OutClosed = $true
                } else {
                    $Session.OutLines.Add($line)
                    try {
                        $frame = $line | ConvertFrom-Json -Depth 8
                        if ($null -ne $frame -and $null -ne $frame.PSObject.Properties['type']) {
                            $Session.Frames.Add($frame)
                        }
                    } catch { }
                    $Session.OutTask = $Session.Process.StandardOutput.ReadLineAsync()
                }
            } catch { $Session.OutClosed = $true }
        }
        if (-not $Session.ErrClosed -and $Session.ErrTask.IsCompleted) {
            try {
                $line = $Session.ErrTask.Result
                if ($null -eq $line) {
                    $Session.ErrClosed = $true
                } else {
                    $Session.ErrLines.Add($line)
                    if ($line -match '^\[aw-swe-omp-observer\]\s+(.+)$') {
                        try {
                            $parsed = $Matches[1] | ConvertFrom-Json -Depth 8
                            $Session.ObserverRecords.Add((ConvertTo-FilteredObserverRecord -InputObject $parsed))
                        } catch { }
                    }
                    $Session.ErrTask = $Session.Process.StandardError.ReadLineAsync()
                }
            } catch { $Session.ErrClosed = $true }
        }
        if ($null -ne $Until -and (& $Until $Session)) { return $true }
        if ([DateTime]::UtcNow -ge $deadline) { return $false }
        if ($Session.OutClosed -and $Session.ErrClosed) { return $false }
        Start-Sleep -Milliseconds 20
    }
}

function Stop-OmpRpcSession {
    param([Parameter(Mandatory = $true)]$Session)
    try { $Session.Process.StandardInput.Close() } catch { }
    if (-not $Session.Process.WaitForExit(2500)) {
        try { $Session.Process.Kill($true) } catch { }
        [void]$Session.Process.WaitForExit(2500)
    }
    [void](Update-OmpRpcSession -Session $Session -WaitMs 250)
    $exitCode = -1
    try { $exitCode = $Session.Process.ExitCode } catch { }
    $Session.Process.Dispose()
    return $exitCode
}

function Send-OmpRpcPrompt {
    param(
        [Parameter(Mandatory = $true)]$Session,
        [Parameter(Mandatory = $true)][string]$Message
    )
    $Session.CommandId += 1
    $id = 'c' + $Session.CommandId
    $frame = [ordered]@{ id = $id; type = 'prompt'; message = $Message }
    $Session.Process.StandardInput.WriteLine(($frame | ConvertTo-Json -Compress))
    $Session.Process.StandardInput.Flush()
    return $id
}

function Find-SessionFrame {
    param($Session, [string]$Type, [string]$Id = '')
    foreach ($frame in $Session.Frames) {
        if ([string]$frame.type -ne $Type) { continue }
        if ($Id -and [string]$frame.id -ne $Id) { continue }
        return $frame
    }
    return $null
}

function Find-ObserverRecord {
    param($Session, [string]$Status, [string]$Outcome = '')
    foreach ($record in $Session.ObserverRecords) {
        if ([string]$record['status'] -ne $Status) { continue }
        if ($Outcome -and [string]$record['outcome'] -ne $Outcome) { continue }
        return $record
    }
    return $null
}

function Get-CapabilityRecords {
    param($Session)
    return @($Session.ObserverRecords | Where-Object { $_['status'] -eq 'session_capability' })
}

function Get-LastCapabilityRecord {
    param($Session)
    $records = @(Get-CapabilityRecords -Session $Session)
    if ($records.Count -eq 0) { return $null }
    return $records[$records.Count - 1]
}

function Test-SessionReadyFrame {
    param($Session)
    return $null -ne (Find-SessionFrame -Session $Session -Type 'ready')
}

function Test-SessionObserverReady {
    param($Session)
    foreach ($record in @(Get-CapabilityRecords -Session $Session)) {
        $batch = $record['capabilities']['observer_batch']
        if ($record['loaded'] -eq 'loaded' -and $null -ne $batch -and $batch['state'] -eq 'ready') { return $true }
    }
    return $false
}

function Test-SessionObserverUnavailable {
    param($Session)
    if ($null -ne (Find-ObserverRecord -Session $Session -Status 'capability_incomplete')) { return $true }
    foreach ($record in @(Get-CapabilityRecords -Session $Session)) {
        if ($record['handshake'] -in @('unavailable', 'incompatible')) { return $true }
    }
    return $false
}

function Test-PlannerNotPromoted {
    param($Session)
    $records = @(Get-CapabilityRecords -Session $Session)
    if ($records.Count -eq 0) { return $false }
    $sawPlanner = $false
    foreach ($record in $records) {
        $planner = $record['capabilities']['planner']
        if ($null -eq $planner) { continue }
        $sawPlanner = $true
        if ($planner['state'] -eq 'ready') { return $false }
        if ($planner['reason'] -ne 'planner_capability_unavailable') { return $false }
    }
    return $sawPlanner
}

function New-SessionEnvironmentMetrics {
    param($Session)
    $records = @(Get-CapabilityRecords -Session $Session)
    $liveRecords = @($records | Where-Object {
            $reason = $_['capabilities']['observer_batch']['reason']
            $reason -ne 'session_shutdown'
        })
    $readyRecord = @($liveRecords | Where-Object {
            $_['capabilities']['observer_batch']['state'] -eq 'ready'
        }) | Select-Object -Last 1
    $last = if ($null -ne $readyRecord) {
        $readyRecord
    } elseif ($liveRecords.Count -gt 0) {
        $liveRecords[$liveRecords.Count - 1]
    } elseif ($records.Count -gt 0) {
        $records[$records.Count - 1]
    } else {
        $null
    }
    $batch = $null
    foreach ($record in $Session.ObserverRecords) {
        if ($record['status'] -eq 'batch_result' -and $record['outcome'] -eq 'ok') { $batch = $record }
    }
    return @{
        ready_frame = [bool](Test-SessionReadyFrame -Session $Session)
        extension_loaded = $null -ne (Find-ObserverRecord -Session $Session -Status 'extension_loaded')
        capability_records = $records.Count
        loaded = if ($null -ne $last) { [string]$last['loaded'] } else { '' }
        handshake = if ($null -ne $last) { [string]$last['handshake'] } else { '' }
        observer_batch_ready = [bool](Test-SessionObserverReady -Session $Session)
        batch_ok = $null -ne $batch
        planner_not_promoted = [bool](Test-PlannerNotPromoted -Session $Session)
    }
}

function Invoke-DiscoveryStartupProbe {
    param(
        [Parameter(Mandatory = $true)][string]$OmpPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ProfileDir,
        [Parameter(Mandatory = $true)][string]$ObserverBinary,
        [Parameter(Mandatory = $true)][string]$ObserverRoot,
        [switch]$NoExtensions,
        [switch]$ExplicitExtension,
        [string]$EntryPath = ''
    )
    $extra = @('--mode', 'rpc', '--no-ui')
    if ($ExplicitExtension) {
        $extra += @('--no-extensions', '--extension', $EntryPath)
    } elseif ($NoExtensions) {
        $extra += @('--no-extensions')
    }
    $session = Start-OmpRpcSession -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $ProfileDir `
        -ObserverBinary $ObserverBinary -ObserverRoot $ObserverRoot -ExtraArguments $extra
    [void](Update-OmpRpcSession -Session $session -WaitMs 15000 -Until { param($s) Test-SessionReadyFrame -Session $s })
    if ($ExplicitExtension) {
        [void](Update-OmpRpcSession -Session $session -WaitMs 15000 -Until { param($s) Test-SessionObserverReady -Session $s })
        [void](Update-OmpRpcSession -Session $session -WaitMs 700)
    } elseif ($NoExtensions) {
        [void](Update-OmpRpcSession -Session $session -WaitMs 1200)
    } else {
        [void](Update-OmpRpcSession -Session $session -WaitMs 15000 -Until { param($s) Test-SessionObserverReady -Session $s })
        [void](Update-OmpRpcSession -Session $session -WaitMs 700)
    }
    $exitCode = Stop-OmpRpcSession -Session $session
    $metrics = New-SessionEnvironmentMetrics -Session $session
    $metrics['exit_code'] = $exitCode
    return [pscustomobject]@{ Metrics = $metrics; Session = $session }
}

function Invoke-IncompatibleEngineProbe {
    param(
        [Parameter(Mandatory = $true)][string]$OmpPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ProfileDir,
        [Parameter(Mandatory = $true)][string]$IncompatibleBinary,
        [Parameter(Mandatory = $true)][string]$EntryPath
    )
    $session = Start-OmpRpcSession -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $ProfileDir `
        -ObserverBinary $IncompatibleBinary -ObserverRoot $FixtureRoot `
        -ExtraArguments @('--mode', 'rpc', '--no-ui', '--no-extensions', '--extension', $EntryPath)
    [void](Update-OmpRpcSession -Session $session -WaitMs 12000 -Until { param($s) Test-SessionReadyFrame -Session $s })
    [void](Update-OmpRpcSession -Session $session -WaitMs 12000 -Until { param($s) Test-SessionObserverUnavailable -Session $s })
    [void](Update-OmpRpcSession -Session $session -WaitMs 400)
    $exitCode = Stop-OmpRpcSession -Session $session
    $metrics = New-SessionEnvironmentMetrics -Session $session
    $metrics['exit_code'] = $exitCode
    return [pscustomobject]@{ Metrics = $metrics; Session = $session }
}

function Invoke-LiveCapabilityCase {
    param(
        [Parameter(Mandatory = $true)]$Case,
        [Parameter(Mandatory = $true)][string]$OmpPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ProfileDir,
        [Parameter(Mandatory = $true)][string]$ObserverBinary,
        [Parameter(Mandatory = $true)][string]$EntryPath,
        [Parameter(Mandatory = $true)][string]$ScratchPath
    )
    $metrics = @{}
    try {
        $readyProbe = Invoke-DiscoveryStartupProbe -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $ProfileDir `
            -ObserverBinary $ObserverBinary -ObserverRoot $FixtureRoot -ExplicitExtension -EntryPath $EntryPath
        $readyMetrics = $readyProbe.Metrics
        $readyOk = $readyMetrics.ready_frame -and $readyMetrics.extension_loaded -and
            ($readyMetrics.loaded -eq 'loaded') -and ($readyMetrics.handshake -eq 'compatible') -and
            $readyMetrics.observer_batch_ready -and $readyMetrics.batch_ok -and $readyMetrics.planner_not_promoted
        $noExtProbe = Invoke-DiscoveryStartupProbe -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $ProfileDir `
            -ObserverBinary $ObserverBinary -ObserverRoot $FixtureRoot -NoExtensions
        $noExtOk = $noExtProbe.Metrics.ready_frame -and ($noExtProbe.Metrics.extension_loaded -eq $false) -and
            ($noExtProbe.Metrics.capability_records -eq 0)
        $missingBinary = Join-Path $ScratchPath 'missing-engine\aw-swe.exe'
        $missingProbe = Invoke-IncompatibleEngineProbe -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $ProfileDir `
            -IncompatibleBinary $missingBinary -EntryPath $EntryPath
        $missingOk = $missingProbe.Metrics.ready_frame -and $missingProbe.Metrics.extension_loaded -and
            (-not $missingProbe.Metrics.observer_batch_ready) -and (-not $missingProbe.Metrics.batch_ok) -and
            $missingProbe.Metrics.planner_not_promoted
        $whereExe = Join-Path $env:SystemRoot 'System32\where.exe'
        $incompatibleBinary = Join-Path $ScratchPath 'incompatible-engine.exe'
        if (Test-Path -LiteralPath $whereExe -PathType Leaf) {
            Copy-Item -LiteralPath $whereExe -Destination $incompatibleBinary -Force
        } else {
            Copy-Item -LiteralPath $ObserverBinary -Destination $incompatibleBinary -Force
        }
        $incompatibleProbe = Invoke-IncompatibleEngineProbe -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $ProfileDir `
            -IncompatibleBinary $incompatibleBinary -EntryPath $EntryPath
        $incompatibleOk = $incompatibleProbe.Metrics.ready_frame -and $incompatibleProbe.Metrics.extension_loaded -and
            (-not $incompatibleProbe.Metrics.observer_batch_ready) -and (-not $incompatibleProbe.Metrics.batch_ok) -and
            $incompatibleProbe.Metrics.planner_not_promoted
        $metrics['explicit_loaded_ready'] = [bool]$readyOk
        $metrics['loaded_ready_checks'] = [ordered]@{
            extension_loaded = [bool]$readyMetrics.extension_loaded
            loaded = ($readyMetrics.loaded -eq 'loaded')
            handshake = ($readyMetrics.handshake -eq 'compatible')
            observer_batch_ready = [bool]$readyMetrics.observer_batch_ready
            batch_ok = [bool]$readyMetrics.batch_ok
            planner_not_promoted = [bool]$readyMetrics.planner_not_promoted
        }
        $metrics['without_extension_not_loaded'] = [bool]$noExtOk
        $metrics['engine_missing_not_ready'] = [bool]$missingOk
        $metrics['engine_incompatible_not_ready'] = [bool]$incompatibleOk
        $metrics['capability_records'] = $readyMetrics.capability_records
        if (-not $readyMetrics.ready_frame) {
            return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'rpc_startup_probe' `
                -Verdict 'setup_error' -Reason 'rpc_probe_unavailable' -Metrics $metrics -Oracle $Case.oracle
        }
        $ok = $readyOk -and $noExtOk -and $missingOk -and $incompatibleOk
        return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'rpc_startup_probe' `
            -Verdict $(if ($ok) { 'pass' } else { 'fail' }) -Reason $(if ($ok) { '' } else { 'capability_state_mismatch' }) `
            -Metrics $metrics -Oracle $Case.oracle
    } catch {
        return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'rpc_startup_probe' `
            -Verdict 'setup_error' -Reason 'omp_probe_start_failed' -Metrics $metrics -Oracle $Case.oracle
    }
}

function Invoke-InstallerAction {
    param(
        [Parameter(Mandatory = $true)][string]$PwshPath,
        [Parameter(Mandatory = $true)][string]$InstallerPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ProfileDir,
        [Parameter(Mandatory = $true)][string]$Action,
        [switch]$Consent
    )
    $arguments = @('-NoProfile', '-File', $InstallerPath, '-Action', $Action, '-Scope', 'User',
        '-AgentDir', $ProfileDir, '-ProjectRoot', $FixtureRoot, '-Json')
    if ($Consent) { $arguments += '-Consent' }
    $run = Invoke-Process -FilePath $PwshPath -Arguments $arguments -WorkingDirectory $FixtureRoot -TimeoutMs 120000
    $report = $null
    $text = $run.StdOut.Trim()
    $start = $text.IndexOf('{')
    $end = $text.LastIndexOf('}')
    if ($start -ge 0 -and $end -gt $start) {
        try { $report = $text.Substring($start, $end - $start + 1) | ConvertFrom-Json -Depth 12 } catch { }
    }
    return [pscustomobject]@{
        ExitCode = $run.ExitCode
        TimedOut = $run.TimedOut
        Report = $report
    }
}

function Get-InstallerMetrics {
    param($InstallerResult)
    $report = $InstallerResult.Report
    return @{
        exit = [int]$InstallerResult.ExitCode
        timed_out = [bool]$InstallerResult.TimedOut
        report_present = ($null -ne $report)
        status = if ($null -ne $report) { [string]$report.status } else { '' }
        writes_performed = if ($null -ne $report) { [bool]$report.writes_performed } else { $false }
        installed = if ($null -ne $report) { [bool]$report.installed } else { $false }
        written_count = if ($null -ne $report) { @($report.written).Count } else { 0 }
        removed_count = if ($null -ne $report) { @($report.removed).Count } else { 0 }
        conflict_count = if ($null -ne $report) { @($report.conflicts).Count } else { 0 }
        payload_sha256 = if ($null -ne $report) { [string]$report.payload_sha256 } else { '' }
    }
}

function Invoke-LiveInstallLifecycleCase {
    param(
        [Parameter(Mandatory = $true)]$Case,
        [Parameter(Mandatory = $true)][string]$OmpPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ObserverBinary,
        [Parameter(Mandatory = $true)][string]$ScratchPath,
        [Parameter(Mandatory = $true)][string]$InstallerPath,
        [Parameter(Mandatory = $true)][string]$PwshPath
    )
    $metrics = @{}
    try {
        $isolatedProfile = Join-Path $ScratchPath 'isolated-profile'
        if (Test-Path -LiteralPath $isolatedProfile) { Remove-Item -LiteralPath $isolatedProfile -Recurse -Force }
        New-Item -ItemType Directory -Path $isolatedProfile -Force | Out-Null
        $sentinel = Join-Path $isolatedProfile 'sentinel.txt'
        Write-Utf8NoBom -Path $sentinel -Text "fixture sentinel`n"
        $sentinelHash = Get-Sha256Hex -Path $sentinel
        $hookPath = Join-Path $FixtureRoot '.git\hooks\pre-commit'
        Write-Utf8NoBom -Path $hookPath -Text "# fixture hook sentinel`n"
        $hookHash = Get-Sha256Hex -Path $hookPath

        $baseline = Invoke-DiscoveryStartupProbe -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $isolatedProfile `
            -ObserverBinary $ObserverBinary -ObserverRoot $FixtureRoot
        $baselineOk = $baseline.Metrics.ready_frame -and ($baseline.Metrics.extension_loaded -eq $false) -and
            ($baseline.Metrics.capability_records -eq 0)
        $profileTreeBefore = Get-TreeDigest -Root $isolatedProfile

        $previewResult = Invoke-InstallerAction -PwshPath $PwshPath -InstallerPath $InstallerPath -FixtureRoot $FixtureRoot `
            -ProfileDir $isolatedProfile -Action 'Preview'
        $preview = Get-InstallerMetrics -InstallerResult $previewResult
        $profileTreeAfterPreview = Get-TreeDigest -Root $isolatedProfile
        $previewOk = ($preview.exit -eq 0) -and ($preview.status -eq 'preview') -and
            (-not $preview.writes_performed) -and (-not $preview.installed) -and
            ($profileTreeAfterPreview -eq $profileTreeBefore)

        $installResult = Invoke-InstallerAction -PwshPath $PwshPath -InstallerPath $InstallerPath -FixtureRoot $FixtureRoot `
            -ProfileDir $isolatedProfile -Action 'Install' -Consent
        $install = Get-InstallerMetrics -InstallerResult $installResult
        $installDir = Join-Path $isolatedProfile 'extensions\aw-swe'
        $inventoryPresent = Test-Path -LiteralPath (Join-Path $installDir 'aw-swe-inventory.json') -PathType Leaf
        $entryPresent = Test-Path -LiteralPath (Join-Path $installDir 'index.ts') -PathType Leaf
        $installOk = ($install.exit -eq 0) -and ($install.status -in @('installed', 'upgraded')) -and
            $install.writes_performed -and $install.installed -and ($install.written_count -gt 0) -and
            $inventoryPresent -and $entryPresent

        $notLoaded = Invoke-DiscoveryStartupProbe -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $isolatedProfile `
            -ObserverBinary $ObserverBinary -ObserverRoot $FixtureRoot -NoExtensions
        $notLoadedOk = $notLoaded.Metrics.ready_frame -and ($notLoaded.Metrics.extension_loaded -eq $false) -and
            ($notLoaded.Metrics.capability_records -eq 0)

        $loaded = Invoke-DiscoveryStartupProbe -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $isolatedProfile `
            -ObserverBinary $ObserverBinary -ObserverRoot $FixtureRoot
        $loadedOk = $loaded.Metrics.ready_frame -and $loaded.Metrics.extension_loaded -and
            ($loaded.Metrics.loaded -eq 'loaded') -and ($loaded.Metrics.handshake -eq 'compatible') -and
            $loaded.Metrics.observer_batch_ready -and $loaded.Metrics.batch_ok -and $loaded.Metrics.planner_not_promoted

        $uninstallResult = Invoke-InstallerAction -PwshPath $PwshPath -InstallerPath $InstallerPath -FixtureRoot $FixtureRoot `
            -ProfileDir $isolatedProfile -Action 'Uninstall' -Consent
        $uninstall = Get-InstallerMetrics -InstallerResult $uninstallResult
        $installDirAbsent = -not (Test-Path -LiteralPath $installDir)
        $inventoryAbsent = -not (Test-Path -LiteralPath (Join-Path $installDir 'aw-swe-inventory.json'))
        $uninstallOk = ($uninstall.exit -eq 0) -and ($uninstall.status -eq 'uninstalled') -and
            $uninstall.writes_performed -and (-not $uninstall.installed) -and ($uninstall.removed_count -gt 0) -and
            $installDirAbsent -and $inventoryAbsent

        $fresh = Invoke-DiscoveryStartupProbe -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $isolatedProfile `
            -ObserverBinary $ObserverBinary -ObserverRoot $FixtureRoot
        $freshOk = $fresh.Metrics.ready_frame -and ($fresh.Metrics.extension_loaded -eq $false) -and
            ($fresh.Metrics.capability_records -eq 0)

        $sentinelPreserved = (Test-Path -LiteralPath $sentinel) -and ((Get-Sha256Hex -Path $sentinel) -eq $sentinelHash)
        $hookPreserved = (Test-Path -LiteralPath $hookPath) -and ((Get-Sha256Hex -Path $hookPath) -eq $hookHash)

        $metrics = @{
            baseline_uninstalled = [bool]$baselineOk
            preview_exit = $preview.exit
            preview_writes_performed = $preview.writes_performed
            preview_tree_unchanged = ($profileTreeAfterPreview -eq $profileTreeBefore)
            install_status = $install.status
            install_written_count = $install.written_count
            inventory_present = [bool]$inventoryPresent
            entry_present = [bool]$entryPresent
            installed_not_loaded = [bool]$notLoadedOk
            loaded_ready = [bool]$loadedOk
            loaded_ready_checks = [ordered]@{
                extension_loaded = [bool]$loaded.Metrics.extension_loaded
                loaded = ($loaded.Metrics.loaded -eq 'loaded')
                handshake = ($loaded.Metrics.handshake -eq 'compatible')
                observer_batch_ready = [bool]$loaded.Metrics.observer_batch_ready
                batch_ok = [bool]$loaded.Metrics.batch_ok
                planner_not_promoted = [bool]$loaded.Metrics.planner_not_promoted
            }
            uninstall_status = $uninstall.status
            uninstall_removed_count = $uninstall.removed_count
            install_dir_absent = [bool]$installDirAbsent
            fresh_after_uninstall_not_loaded = [bool]$freshOk
            profile_sentinel_preserved = [bool]$sentinelPreserved
            hook_sentinel_preserved = [bool]$hookPreserved
            payload_sha256 = $install.payload_sha256
        }
        $ok = $baselineOk -and $previewOk -and $installOk -and $notLoadedOk -and $loadedOk -and
            $uninstallOk -and $freshOk -and $sentinelPreserved -and $hookPreserved
        if (-not $baseline.Metrics.ready_frame) {
            return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'rpc_startup_probe' `
                -Verdict 'setup_error' -Reason 'rpc_probe_unavailable' -Metrics $metrics -Oracle $Case.oracle
        }
        return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'installer_scratch' `
            -Verdict $(if ($ok) { 'pass' } else { 'fail' }) -Reason $(if ($ok) { '' } else { 'install_lifecycle_mismatch' }) `
            -Metrics $metrics -Oracle $Case.oracle
    } catch {
        return New-CaseRow -Id $Case.id -Criterion $Case.criterion -Title $Case.title -Channel 'installer_scratch' `
            -Verdict 'setup_error' -Reason 'install_lifecycle_setup_failed' -Metrics $metrics -Oracle $Case.oracle
    }
}

