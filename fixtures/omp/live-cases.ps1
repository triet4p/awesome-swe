function Read-LiveSink {
    param([string]$Path)
    if (-not $Path -or -not (Test-Path -LiteralPath $Path -PathType Leaf)) { return @() }
    $entries = [System.Collections.Generic.List[object]]::new()
    try {
        foreach ($line in [System.IO.File]::ReadAllLines($Path)) {
            if (-not $line.Trim()) { continue }
            try { $entries.Add(($line | ConvertFrom-Json -Depth 12)) } catch { }
        }
    } catch { }
    return @($entries.ToArray())
}

function Wait-SinkProbeReady {
    param([string]$SinkPath, [int]$TimeoutMs = 15000)
    $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
    while ([DateTime]::UtcNow -lt $deadline) {
        foreach ($entry in @(Read-LiveSink -Path $SinkPath)) {
            if ($entry.kind -ne 'observer') { continue }
            $record = $entry.record
            if ($record.status -eq 'session_capability' -and $record.loaded -eq 'loaded' -and
                $null -ne $record.capabilities -and $null -ne $record.capabilities.observer_batch -and
                $record.capabilities.observer_batch.state -eq 'ready') { return $true }
        }
        Start-Sleep -Milliseconds 100
    }
    return $false
}

function Invoke-ProbeCommandRun {
    param(
        [Parameter(Mandatory = $true)][string]$OmpPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ProfileDir,
        [Parameter(Mandatory = $true)][string]$ObserverBinary,
        [Parameter(Mandatory = $true)][string]$ProbePath,
        [Parameter(Mandatory = $true)][string]$SinkPath,
        [Parameter(Mandatory = $true)][string[]]$Commands,
        [switch]$NoUi,
        [int]$TimeoutMs = 30000
    )
    if (Test-Path -LiteralPath $SinkPath) { Remove-Item -LiteralPath $SinkPath -Force }
    $modeArgs = @('--mode', 'rpc')
    if ($NoUi) { $modeArgs += '--no-ui' }
    $session = Start-OmpRpcSession -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $ProfileDir `
        -ObserverBinary $ObserverBinary -ObserverRoot $FixtureRoot `
        -ExtraArguments ($modeArgs + @('--no-extensions', '--extension', $ProbePath)) `
        -ExtraEnvironment @{ AW_SWE_LIVE_SINK = $SinkPath }
    [void](Update-OmpRpcSession -Session $session -WaitMs 15000 -Until { param($s) Test-SessionReadyFrame -Session $s })
    $ready = Test-SessionReadyFrame -Session $session
    $sinkReady = $false
    if ($ready) {
        $sinkReady = Wait-SinkProbeReady -SinkPath $SinkPath -TimeoutMs 15000
        [void](Update-OmpRpcSession -Session $session -WaitMs 250)
    }
    $results = [System.Collections.Generic.List[object]]::new()
    if ($ready -and $sinkReady) {
        foreach ($command in $Commands) {
            $id = Send-OmpRpcPrompt -Session $session -Message $command
            [void](Update-OmpRpcSession -Session $session -WaitMs $TimeoutMs -Until {
                    param($s)
                    $null -ne (Find-SessionFrame -Session $s -Type 'prompt_result' -Id $id)
                })
            $frame = Find-SessionFrame -Session $session -Type 'prompt_result' -Id $id
            $results.Add([ordered]@{
                    got = ($null -ne $frame)
                    agent_invoked = if ($null -ne $frame) { [bool]$frame.agentInvoked } else { $false }
                    status = if ($null -ne $frame) { [string]$frame.status } else { '' }
                    settled = if ($null -ne $frame) { [bool]$frame.sessionSettled } else { $false }
                })
        }
        [void](Update-OmpRpcSession -Session $session -WaitMs 500)
    }
    $setStatusCount = 0
    $notifyCount = 0
    foreach ($frame in $session.Frames) {
        if ([string]$frame.type -ne 'extension_ui_request') { continue }
        if ([string]$frame.method -eq 'setStatus') { $setStatusCount += 1 }
        if ([string]$frame.method -eq 'notify') { $notifyCount += 1 }
    }
    $exitCode = Stop-OmpRpcSession -Session $session
    $sink = @(Read-LiveSink -Path $SinkPath)
    return [pscustomobject]@{
        Ready = $ready
        SinkReady = $sinkReady
        Results = @($results.ToArray())
        SetStatusFrames = $setStatusCount
        NotifyFrames = $notifyCount
        ExitCode = $exitCode
        Sink = $sink
    }
}

function Invoke-ProbeTurnRun {
    param(
        [Parameter(Mandatory = $true)][string]$OmpPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ProfileDir,
        [Parameter(Mandatory = $true)][string]$ObserverBinary,
        [Parameter(Mandatory = $true)][string]$ProbePath,
        [Parameter(Mandatory = $true)][string]$SinkPath,
        [int]$TurnTimeoutMs = 120000
    )
    if (Test-Path -LiteralPath $SinkPath) { Remove-Item -LiteralPath $SinkPath -Force }
    $session = Start-OmpRpcSession -OmpPath $OmpPath -FixtureRoot $FixtureRoot -ProfileDir $ProfileDir `
        -ObserverBinary $ObserverBinary -ObserverRoot $FixtureRoot `
        -ExtraArguments @('--mode', 'rpc', '--no-ui', '--no-extensions', '--extension', $ProbePath) `
        -ExtraEnvironment @{ AW_SWE_LIVE_SINK = $SinkPath }
    [void](Update-OmpRpcSession -Session $session -WaitMs 15000 -Until { param($s) Test-SessionReadyFrame -Session $s })
    $ready = Test-SessionReadyFrame -Session $session
    $sinkReady = $false
    $frame = $null
    if ($ready) {
        $sinkReady = Wait-SinkProbeReady -SinkPath $SinkPath -TimeoutMs 15000
        [void](Update-OmpRpcSession -Session $session -WaitMs 250)
        $id = Send-OmpRpcPrompt -Session $session -Message $script:FixturePrompt
        [void](Update-OmpRpcSession -Session $session -WaitMs $TurnTimeoutMs -Until {
                param($s)
                $null -ne (Find-SessionFrame -Session $s -Type 'prompt_result' -Id $id)
            })
        $frame = Find-SessionFrame -Session $session -Type 'prompt_result' -Id $id
        [void](Update-OmpRpcSession -Session $session -WaitMs 3000 -Until {
                param($s)
                $lines = @(Read-LiveSink -Path $SinkPath)
                @($lines | Where-Object { $_.kind -eq 'hook' -and $_.hook -eq 'session_stop' }).Count -gt 0
            })
        [void](Update-OmpRpcSession -Session $session -WaitMs 300)
    }
    $exitCode = Stop-OmpRpcSession -Session $session
    $sink = @(Read-LiveSink -Path $SinkPath)
    return [pscustomobject]@{
        Ready = $ready
        SinkReady = $sinkReady
        PromptResult = $frame
        Completed = ($null -ne $frame -and [string]$frame.status -eq 'completed' -and [bool]$frame.agentInvoked)
        ExitCode = $exitCode
        Sink = $sink
    }
}

function Get-SinkStatusViews {
    param([object[]]$Sink)
    $views = @{}
    foreach ($entry in $Sink) {
        if ($entry.kind -ne 'status') { continue }
        $record = $entry.record
        if ($record.stop -and [bool]$record.stop.requested) { continue }
        $views[[string]$record.view] = $record
    }
    return $views
}

function Get-SinkStopReport {
    param([object[]]$Sink)
    $found = $null
    foreach ($entry in $Sink) {
        if ($entry.kind -ne 'status') { continue }
        $record = $entry.record
        if ($record.stop -and [bool]$record.stop.requested) { $found = $record }
    }
    return $found
}

function Get-SinkPreStopStatus {
    param([object[]]$Sink)
    $found = $null
    foreach ($entry in $Sink) {
        if ($entry.kind -ne 'status') { continue }
        $record = $entry.record
        if ($record.view -eq 'status' -and -not ($record.stop -and [bool]$record.stop.requested)) { $found = $record }
    }
    return $found
}

function Test-GuidanceSink {
    param([object[]]$Sink, [switch]$TurnConfirmed)
    $prepared = 0
    $delivered = 0
    $firstPrepared = -1
    $firstDelivered = -1
    $turnHooks = 0
    $hookDelivered = 0
    for ($index = 0; $index -lt $Sink.Count; $index++) {
        $entry = $Sink[$index]
        if ($entry.kind -eq 'guidance') {
            if ($entry.record.status -eq 'prepared') {
                $prepared += 1
                if ($firstPrepared -lt 0) { $firstPrepared = $index }
            }
            if ($entry.record.status -eq 'delivered' -and $entry.record.outcome -eq 'delivered') {
                $delivered += 1
                if ($firstDelivered -lt 0) { $firstDelivered = $index }
            }
        }
        if ($entry.kind -eq 'hook' -and $entry.hook -eq 'turn_start') {
            $turnHooks += 1
            if ($null -ne $entry.guidance -and [int]$entry.guidance.delivered -gt 0) {
                $hookDelivered = [Math]::Max($hookDelivered, [int]$entry.guidance.delivered)
            }
        }
    }
    $ok = ($prepared -ge 1) -and ($delivered -ge 1) -and ($hookDelivered -ge 1) -and
        ($firstPrepared -ge 0) -and ($firstDelivered -gt $firstPrepared)
    $metrics = @{
        prepared_reports = $prepared
        delivered_reports = $delivered
        turn_start_hooks = $turnHooks
        confirmed_delivered = $hookDelivered
        prepared_before_delivered = ($firstPrepared -ge 0 -and $firstDelivered -gt $firstPrepared)
    }
    if ($ok) {
        return [pscustomobject]@{ Verdict = 'pass'; Reason = ''; Metrics = $metrics }
    }
    if (-not $TurnConfirmed -or $turnHooks -eq 0) {
        return [pscustomobject]@{ Verdict = 'unmeasured'; Reason = 'turn_not_confirmed'; Metrics = $metrics }
    }
    return [pscustomobject]@{ Verdict = 'fail'; Reason = 'guidance_honesty_mismatch'; Metrics = $metrics }
}

function Test-StopSink {
    param([object[]]$Sink)
    $stop = Get-SinkStopReport -Sink $Sink
    $pre = Get-SinkPreStopStatus -Sink $Sink
    $hookCount = @($Sink | Where-Object { $_.kind -eq 'hook' -and $_.hook -eq 'session_stop' }).Count
    if ($null -eq $stop) {
        return [pscustomobject]@{
            Verdict = 'unmeasured'; Reason = 'stop_not_confirmed'
            Metrics = @{ stop_report = $false; session_stop_hooks = $hookCount }
        }
    }
    $preserved = $true
    if ($null -ne $pre) {
        foreach ($field in @('total', 'blockers', 'gaps', 'pending_review', 'advisory', 'resolved', 'stale')) {
            if ([int]$pre.counts.$field -ne [int]$stop.counts.$field) { $preserved = $false }
        }
    }
    $ok = ([bool]$stop.stop.allowed -eq $true) -and ([string]$stop.stop.decision -eq 'allow') -and
        ([int]$stop.stop.blocker_count -ge 1) -and ([int]$stop.stop.gap_count -ge 1) -and
        ([int]$stop.stop.pending_count -ge 1) -and ([int]$stop.stop.resolved_count -ge 1) -and $preserved
    $metrics = @{
        stop_report = $true
        session_stop_hooks = $hookCount
        allowed = [bool]$stop.stop.allowed
        decision = [string]$stop.stop.decision
        meaning = [string]$stop.stop.meaning
        blocker_count = [int]$stop.stop.blocker_count
        gap_count = [int]$stop.stop.gap_count
        pending_count = [int]$stop.stop.pending_count
        resolved_count = [int]$stop.stop.resolved_count
        counts_preserved = [bool]$preserved
    }
    if ($ok) {
        return [pscustomobject]@{ Verdict = 'pass'; Reason = ''; Metrics = $metrics }
    }
    return [pscustomobject]@{ Verdict = 'fail'; Reason = 'stop_not_preserved'; Metrics = $metrics }
}

function Test-NoUiPresentation {
    param($Run, [string[]]$Views)
    if (-not $Run.Ready -or -not $Run.SinkReady) {
        return [pscustomobject]@{ Verdict = 'fail'; Reason = 'probe_not_ready'; Metrics = @{ ready = [bool]$Run.Ready; sink_ready = [bool]$Run.SinkReady } }
    }
    $resultsOk = $Run.Results.Count -eq $Views.Count
    $agentInvoked = $false
    foreach ($result in $Run.Results) {
        if (-not $result.got -or [bool]$result.agent_invoked -or $result.status -ne 'completed') { $resultsOk = $false }
        if ([bool]$result.agent_invoked) { $agentInvoked = $true }
    }
    $statusViews = Get-SinkStatusViews -Sink $Run.Sink
    $uiOk = $true
    $viewOk = $true
    foreach ($view in $Views) {
        if (-not $statusViews.ContainsKey($view)) { $viewOk = $false; continue }
        $record = $statusViews[$view]
        if ([bool]$record.ui.presented -or [bool]$record.ui.status_presented) { $uiOk = $false }
        if ([string]$record.ui.notify_reason -ne 'no_ui_mode' -and [string]$record.ui.status_reason -ne 'no_ui_mode') { $uiOk = $false }
    }
    $turnHooks = @($Run.Sink | Where-Object { $_.kind -eq 'hook' -and $_.hook -eq 'turn_start' }).Count
    $ok = $resultsOk -and $viewOk -and $uiOk -and (-not $agentInvoked) -and ($turnHooks -eq 0)
    $metrics = @{
        command_results = $Run.Results.Count
        commands_matched = [bool]$resultsOk
        views_present = $statusViews.Count
        all_views_present = [bool]$viewOk
        ui_not_presented_headless = [bool]$uiOk
        agent_invoked = [bool]$agentInvoked
        turn_start_hooks = $turnHooks
    }
    if ($ok) { return [pscustomobject]@{ Verdict = 'pass'; Reason = ''; Metrics = $metrics; Digests = (Get-ParityDigests -Views $statusViews -Names $Views) } }
    return [pscustomobject]@{ Verdict = 'fail'; Reason = 'headless_presentation_mismatch'; Metrics = $metrics; Digests = (Get-ParityDigests -Views $statusViews -Names $Views) }
}

function Get-ParityDigests {
    param($Views, [string[]]$Names)
    $digests = @{}
    foreach ($name in $Names) {
        if ($Views.ContainsKey($name)) { $digests[$name] = [string]$Views[$name].parity_sha256 }
    }
    return $digests
}

function Test-UiBridgePresentation {
    param($Baseline, $UiRun, [string[]]$Views)
    $baselineDigests = @{}
    if ($null -ne $Baseline -and $Baseline.Digests) { $baselineDigests = $Baseline.Digests }
    if (-not $UiRun.Ready -or -not $UiRun.SinkReady) {
        return [pscustomobject]@{ Verdict = 'fail'; Reason = 'probe_not_ready'; Metrics = @{ ready = [bool]$UiRun.Ready; sink_ready = [bool]$UiRun.SinkReady } }
    }
    $resultsOk = $UiRun.Results.Count -eq $Views.Count
    foreach ($result in $UiRun.Results) {
        if (-not $result.got -or [bool]$result.agent_invoked -or $result.status -ne 'completed') { $resultsOk = $false }
    }
    $statusViews = Get-SinkStatusViews -Sink $UiRun.Sink
    $viewOk = ($statusViews.Count -eq $Views.Count)
    $uiOk = $true
    $parityOk = $true
    $matched = 0
    foreach ($view in $Views) {
        if (-not $statusViews.ContainsKey($view)) { $viewOk = $false; $parityOk = $false; continue }
        $record = $statusViews[$view]
        if (-not ([bool]$record.ui.presented -or [bool]$record.ui.status_presented)) { $uiOk = $false }
        if (-not $baselineDigests.ContainsKey($view) -or [string]$baselineDigests[$view] -ne [string]$record.parity_sha256) {
            $parityOk = $false
        } else { $matched += 1 }
    }
    $framesOk = ($UiRun.SetStatusFrames -ge 1) -and ($UiRun.NotifyFrames -ge 1)
    $ok = $resultsOk -and $viewOk -and $uiOk -and $parityOk -and $framesOk
    $metrics = @{
        command_results = $UiRun.Results.Count
        commands_matched = [bool]$resultsOk
        views_present = $statusViews.Count
        ui_presented = [bool]$uiOk
        parity_matched_views = $matched
        parity_mismatch = (-not $parityOk)
        ui_set_status_frames = $UiRun.SetStatusFrames
        ui_notify_frames = $UiRun.NotifyFrames
    }
    if ($ok) { return [pscustomobject]@{ Verdict = 'pass'; Reason = ''; Metrics = $metrics } }
    $reason = if (-not $framesOk) { 'ui_bridge_not_presented' } elseif (-not $parityOk) { 'parity_mismatch' } else { 'ui_presentation_mismatch' }
    return [pscustomobject]@{ Verdict = 'fail'; Reason = $reason; Metrics = $metrics }
}

function Test-TuiPresentation {
    param([object[]]$Sink, $BaselineDigests, [string[]]$Views)
    $statusViews = Get-SinkStatusViews -Sink $Sink
    $missing = @($Views | Where-Object { -not $statusViews.ContainsKey($_) })
    if ($missing.Count -eq $Views.Count) {
        return [pscustomobject]@{ Verdict = 'unmeasured'; Reason = 'operator_journey_incomplete'; Metrics = @{ views_present = $statusViews.Count; views_expected = $Views.Count } }
    }
    if ($missing.Count -gt 0) {
        return [pscustomobject]@{ Verdict = 'unmeasured'; Reason = 'operator_journey_incomplete'; Metrics = @{ views_present = $statusViews.Count; views_expected = $Views.Count; missing_views = $missing.Count } }
    }
    $uiOk = $true
    $parityOk = $true
    $matched = 0
    foreach ($view in $Views) {
        $record = $statusViews[$view]
        if (-not ([bool]$record.ui.presented -or [bool]$record.ui.status_presented)) { $uiOk = $false }
        if ($null -eq $BaselineDigests -or -not $BaselineDigests.ContainsKey($view) -or
            [string]$BaselineDigests[$view] -ne [string]$record.parity_sha256) { $parityOk = $false } else { $matched += 1 }
    }
    $ok = $uiOk -and $parityOk
    $metrics = @{
        views_present = $statusViews.Count
        ui_presented = [bool]$uiOk
        parity_matched_views = $matched
        parity_mismatch = (-not $parityOk)
    }
    if ($ok) { return [pscustomobject]@{ Verdict = 'pass'; Reason = ''; Metrics = $metrics } }
    $reason = if (-not $uiOk) { 'tui_ui_not_presented' } elseif (-not $parityOk) { 'parity_mismatch' } else { 'operator_journey_incomplete' }
    return [pscustomobject]@{ Verdict = 'fail'; Reason = $reason; Metrics = $metrics }
}

function Invoke-InteractiveTuiSession {
    param(
        [Parameter(Mandatory = $true)][string]$OmpPath,
        [Parameter(Mandatory = $true)][string]$FixtureRoot,
        [Parameter(Mandatory = $true)][string]$ProfileDir,
        [Parameter(Mandatory = $true)][string]$ObserverBinary,
        [Parameter(Mandatory = $true)][string]$ProbePath,
        [Parameter(Mandatory = $true)][string]$SinkPath,
        [int]$TimeoutMs = 900000
    )
    if (Test-Path -LiteralPath $SinkPath) { Remove-Item -LiteralPath $SinkPath -Force }
    [Console]::Out.WriteLine('TUI_JOURNEY: use a normal refresh-token request, run /swe status, /swe findings, /swe explain DEP-001, /swe coverage, /swe report, /swe config, then exit OMP.')
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $OmpPath
    $psi.UseShellExecute = $false
    $psi.WorkingDirectory = $FixtureRoot
    foreach ($argument in @('--no-session', '--no-rules', '--no-context-files', '--no-skills',
            '--no-extensions', '--extension', $ProbePath, '--cwd', $FixtureRoot)) {
        $psi.ArgumentList.Add([string]$argument)
    }
    $psi.Environment['PI_CODING_AGENT_DIR'] = $ProfileDir
    $psi.Environment['AW_SWE_OBSERVER_BINARY'] = $ObserverBinary
    $psi.Environment['AW_SWE_OBSERVER_ROOT'] = $FixtureRoot
    $psi.Environment['AW_SWE_LIVE_SINK'] = $SinkPath
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $psi
    [void]$process.Start()
    $timedOut = $false
    if (-not $process.WaitForExit($TimeoutMs)) {
        $timedOut = $true
        try { $process.Kill($true) } catch { }
        [void]$process.WaitForExit(5000)
    }
    $exitCode = -1
    try { $exitCode = $process.ExitCode } catch { }
    $process.Dispose()
    return [pscustomobject]@{ TimedOut = $timedOut; ExitCode = $exitCode; SinkPath = $SinkPath }
}

function Invoke-LiveAcceptance {
    param(
        [Parameter(Mandatory = $true)]$Matrix,
        [Parameter(Mandatory = $true)][string]$MatrixPath,
        [Parameter(Mandatory = $true)][string]$Mode,
        [Parameter(Mandatory = $true)][string]$BinaryPath,
        [Parameter(Mandatory = $true)][string]$ScratchPath,
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [Parameter(Mandatory = $true)][string]$LauncherDir,
        [string]$OmpPath = '',
        [string]$ProfilePath = '',
        [int]$TurnTimeoutSeconds = 120
    )
    $preconditions = New-Object 'System.Collections.Generic.List[object]'
    $binaryInfo = Get-BinaryInfo -BinaryPath $BinaryPath
    $preconditions.Add([ordered]@{
            id = 'host_windows_x64'
            status = if ($IsWindows -and [Environment]::Is64BitOperatingSystem) { 'pass' } else { 'fail' }
            reason = if ($IsWindows -and [Environment]::Is64BitOperatingSystem) { '' } else { 'unsupported_host' }
        })
    $preconditions.Add([ordered]@{
            id = 'binary_present_and_versioned'
            status = if ($binaryInfo.Ok) { 'pass' } else { 'fail' }
            reason = $binaryInfo.Reason
        })
    $ompVersion = ''
    $ompOk = $false
    $ompReason = 'omp_argument_missing'
    if ($OmpPath) {
        if (-not (Test-Path -LiteralPath $OmpPath -PathType Leaf)) {
            $ompReason = 'omp_missing'
        } else {
            $versionRun = Invoke-Process -FilePath $OmpPath -Arguments @('--version') -TimeoutMs 20000
            $line = (($versionRun.StdOut -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -First 1)
            if ($null -eq $line) { $line = '' }
            $line = ([string]$line).Trim()
            if (-not $versionRun.TimedOut -and $versionRun.ExitCode -eq 0 -and $line -match '^omp[/ ]v?(\d+\.\d+\.\d+)') {
                $ompVersion = 'omp/' + $Matches[1]
                $ompOk = $true
                $ompReason = ''
            } else {
                $ompReason = 'omp_version_unrecognized'
            }
        }
    }
    $preconditions.Add([ordered]@{
            id = 'omp_present_and_versioned'
            status = if ($ompOk) { 'pass' } else { 'fail' }
            reason = $ompReason
        })
    $entryPath = Join-Path $RepoRoot 'integrations\omp\index.ts'
    $probePath = Join-Path $LauncherDir $script:ProbeName
    $installerPath = Join-Path $RepoRoot 'integrations\omp\install-extension.ps1'
    $preconditions.Add([ordered]@{
            id = 'extension_entry_present'
            status = if (Test-Path -LiteralPath $entryPath -PathType Leaf) { 'pass' } else { 'fail' }
            reason = if (Test-Path -LiteralPath $entryPath -PathType Leaf) { '' } else { 'extension_modules_missing' }
        })
    $preconditions.Add([ordered]@{
            id = 'live_probe_present'
            status = if (Test-Path -LiteralPath $probePath -PathType Leaf) { 'pass' } else { 'fail' }
            reason = if (Test-Path -LiteralPath $probePath -PathType Leaf) { '' } else { 'live_probe_missing' }
        })
    $preconditions.Add([ordered]@{
            id = 'installer_present'
            status = if ((Test-Path -LiteralPath $installerPath -PathType Leaf) -and
                (Test-Path -LiteralPath (Join-Path $RepoRoot 'integrations\omp\install-extension-core.ps1') -PathType Leaf)) { 'pass' } else { 'fail' }
            reason = if ((Test-Path -LiteralPath $installerPath -PathType Leaf) -and
                (Test-Path -LiteralPath (Join-Path $RepoRoot 'integrations\omp\install-extension-core.ps1') -PathType Leaf)) { '' } else { 'installer_missing' }
        })
    $gitPath = Find-Executable -Names @('git.exe', 'git')
    $preconditions.Add([ordered]@{
            id = 'git_available'
            status = if ($gitPath) { 'pass' } else { 'fail' }
            reason = if ($gitPath) { '' } else { 'git_missing' }
        })
    $profileDir = ''
    $profileKind = 'fixture_isolated'
    $profileStaged = $false
    $profileReason = ''
    if ($ProfilePath) {
        $profileKind = 'caller_supplied'
        if (-not (Test-Path -LiteralPath $ProfilePath -PathType Directory)) {
            $profileReason = 'profile_missing'
        } elseif (-not (Test-PathUnder -Path $ProfilePath -Root $ScratchPath)) {
            $profileReason = 'profile_outside_sandbox'
        } else {
            $profileDir = $ProfilePath
            $profileStaged = $true
        }
    } elseif ($env:PI_CODING_AGENT_DIR) {
        $envProfile = [System.IO.Path]::GetFullPath($env:PI_CODING_AGENT_DIR)
        $profileKind = 'env_supplied'
        if (-not (Test-Path -LiteralPath $envProfile -PathType Directory)) {
            $profileReason = 'profile_missing'
        } elseif (-not (Test-PathUnder -Path $envProfile -Root $ScratchPath)) {
            $profileReason = 'profile_outside_sandbox'
        } else {
            $profileDir = $envProfile
            $profileStaged = $true
        }
    } else {
        $profileDir = Join-Path $ScratchPath 'live-profile'
        if (Test-Path -LiteralPath $profileDir) { Remove-Item -LiteralPath $profileDir -Recurse -Force }
        New-Item -ItemType Directory -Path $profileDir -Force | Out-Null
    }
    $preconditions.Add([ordered]@{
            id = 'profile_under_scratch_sandbox'
            status = if ($profileReason) { 'fail' } else { 'pass' }
            reason = $profileReason
        })
    $ttyOk = -not [Console]::IsInputRedirected -and -not [Console]::IsOutputRedirected
    if ($Mode -eq 'Tui') {
        $preconditions.Add([ordered]@{
                id = 'interactive_tty_present'
                status = if ($ttyOk) { 'pass' } else { 'fail' }
                reason = if ($ttyOk) { '' } else { 'tty_required_for_tui' }
            })
    }
    $gitVersion = ''
    if ($gitPath) {
        $gitRun = Invoke-Process -FilePath $gitPath -Arguments @('--version') -TimeoutMs 15000
        $gitVersion = (($gitRun.StdOut -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -First 1)
        if ($null -ne $gitVersion) { $gitVersion = ([string]$gitVersion).Trim() -replace '^git version\s+', '' } else { $gitVersion = '' }
    }
    $toolchain = [ordered]@{
        pwsh = [string]$PSVersionTable.PSVersion
        git = $gitVersion
        omp = $ompVersion
    }
    $profileInfo = [ordered]@{
        kind = $profileKind
        under_scratch = $true
        authenticated_staged = $profileStaged
        cas_source = 'none_available'
    }
    $failed = @($preconditions | Where-Object { $_.status -ne 'pass' })
    $planned = @($Matrix.live.cases).Count
    if ($failed.Count -gt 0) {
        return New-AcceptanceReport -Mode $Mode -Layer 'live' -BinaryVersion $binaryInfo.Version -BinarySha256 $binaryInfo.Sha256 `
            -Toolchain $toolchain -Preconditions @($preconditions.ToArray()) -Profile $profileInfo -Cases @() `
            -PlannedCases $planned -ForcedSetupReason ([string]$failed[0].reason) `
            -Notes @('Live modes require OMP, an under-scratch profile, the extension entry and installer; missing preconditions are setup_error, never pass.')
    }
    try {
        $fixture = New-GitFixture -Root (Join-Path $ScratchPath 'live-fixture')
    } catch {
        return New-AcceptanceReport -Mode $Mode -Layer 'live' -BinaryVersion $binaryInfo.Version -BinarySha256 $binaryInfo.Sha256 `
            -Toolchain $toolchain -Preconditions @($preconditions.ToArray()) -Profile $profileInfo -Cases @() `
            -PlannedCases $planned -ForcedSetupReason 'fixture_build_failed'
    }
    $fixtureInfo = [ordered]@{
        repo = 'live-fixture'
        base_oid = $fixture.BaseOid
        head_oid = $fixture.HeadOid
        matrix_sha256 = Get-Sha256Hex -Path $MatrixPath
    }
    $caseById = @{}
    foreach ($case in @($Matrix.live.cases)) { $caseById[[string]$case.id] = $case }
    $pwshPath = (Get-Process -Id $PID).Path
    $views = @('status', 'findings', 'explain', 'coverage', 'report', 'config')
    $commands = @('/swe status', '/swe findings', '/swe explain DEP-001', '/swe coverage', '/swe report', '/swe config')
    $cases = New-Object 'System.Collections.Generic.List[object]'
    $notes = New-Object 'System.Collections.Generic.List[string]'

    $capabilityCase = $caseById['live-capability-states']
    [Console]::Out.WriteLine('RUN=live-capability-states')
    $cases.Add((Invoke-LiveCapabilityCase -Case $capabilityCase -OmpPath $OmpPath -FixtureRoot $fixture.Root `
                -ProfileDir $profileDir -ObserverBinary $BinaryPath -EntryPath $entryPath -ScratchPath $ScratchPath))

    $lifecycleCase = $caseById['live-install-lifecycle-isolated-profile']
    [Console]::Out.WriteLine('RUN=live-install-lifecycle-isolated-profile')
    $cases.Add((Invoke-LiveInstallLifecycleCase -Case $lifecycleCase -OmpPath $OmpPath -FixtureRoot $fixture.Root `
                -ObserverBinary $BinaryPath -ScratchPath $ScratchPath -InstallerPath $installerPath -PwshPath $pwshPath))

    $sinkBaseline = Join-Path $ScratchPath 'live-sink-baseline.jsonl'
    $baselineRun = Invoke-ProbeCommandRun -OmpPath $OmpPath -FixtureRoot $fixture.Root -ProfileDir $profileDir `
        -ObserverBinary $BinaryPath -ProbePath $probePath -SinkPath $sinkBaseline -Commands $commands -NoUi
    $baselineResult = Test-NoUiPresentation -Run $baselineRun -Views $views
    $baselineDigests = $baselineResult.Digests

    if ($Mode -eq 'Headless') {
        [Console]::Out.WriteLine('RUN=live-guidance-honesty')
        $guidanceCase = $caseById['live-guidance-honesty']
        $turnRun = $null
        if (-not $profileStaged) {
            $cases.Add((New-CaseRow -Id $guidanceCase.id -Criterion $guidanceCase.criterion -Title $guidanceCase.title `
                        -Channel 'rpc_probe' -Verdict 'unmeasured' -Reason 'authenticated_profile_not_staged' `
                        -Metrics @{ profile_staged = $false } -Oracle $guidanceCase.oracle))
        } else {
            $turnRun = Invoke-ProbeTurnRun -OmpPath $OmpPath -FixtureRoot $fixture.Root -ProfileDir $profileDir `
                -ObserverBinary $BinaryPath -ProbePath $probePath -SinkPath (Join-Path $ScratchPath 'live-sink-turn.jsonl') `
                -TurnTimeoutMs ($TurnTimeoutSeconds * 1000)
            if (-not $turnRun.Ready) {
                $cases.Add((New-CaseRow -Id $guidanceCase.id -Criterion $guidanceCase.criterion -Title $guidanceCase.title `
                            -Channel 'rpc_probe' -Verdict 'setup_error' -Reason 'rpc_probe_unavailable' -Oracle $guidanceCase.oracle))
            } elseif (-not $turnRun.Completed) {
                $cases.Add((New-CaseRow -Id $guidanceCase.id -Criterion $guidanceCase.criterion -Title $guidanceCase.title `
                            -Channel 'rpc_probe' -Verdict 'unmeasured' -Reason 'turn_not_confirmed' `
                            -Metrics @{ prompt_completed = $false; sink_ready = [bool]$turnRun.SinkReady } -Oracle $guidanceCase.oracle))
            } else {
                $guidanceResult = Test-GuidanceSink -Sink $turnRun.Sink -TurnConfirmed
                $cases.Add((New-CaseRow -Id $guidanceCase.id -Criterion $guidanceCase.criterion -Title $guidanceCase.title `
                            -Channel 'rpc_probe' -Verdict $guidanceResult.Verdict -Reason $guidanceResult.Reason `
                            -Metrics $guidanceResult.Metrics -Oracle $guidanceCase.oracle))
            }
        }
        $deliveryCase = $caseById['live-delivery-routing-channel']
        $cases.Add((New-CaseRow -Id $deliveryCase.id -Criterion $deliveryCase.criterion -Title $deliveryCase.title `
                    -Channel 'operator_journey' -Verdict 'unmeasured' -Reason 'real_caller_source_and_child_channel_required' `
                    -Metrics @{ real_cas_available = $false; live_child_channel_automated = $false } -Oracle $deliveryCase.oracle))
        [Console]::Out.WriteLine('RUN=live-presentation-parity')
        $presentationCase = $caseById['live-presentation-parity']
        if ($baselineResult.Verdict -ne 'pass') {
            $cases.Add((New-CaseRow -Id $presentationCase.id -Criterion $presentationCase.criterion -Title $presentationCase.title `
                        -Channel 'rpc_probe' -Verdict $baselineResult.Verdict -Reason ("baseline_" + $baselineResult.Reason) `
                        -Metrics $baselineResult.Metrics -Oracle $presentationCase.oracle))
        } else {
            $uiRun = Invoke-ProbeCommandRun -OmpPath $OmpPath -FixtureRoot $fixture.Root -ProfileDir $profileDir `
                -ObserverBinary $BinaryPath -ProbePath $probePath -SinkPath (Join-Path $ScratchPath 'live-sink-ui.jsonl') -Commands $commands
            $uiResult = Test-UiBridgePresentation -Baseline $baselineResult -UiRun $uiRun -Views $views
            $uiMetrics = $uiResult.Metrics
            $uiMetrics['baseline_views_matched'] = $baselineResult.Metrics.views_present
            $cases.Add((New-CaseRow -Id $presentationCase.id -Criterion $presentationCase.criterion -Title $presentationCase.title `
                        -Channel 'rpc_ui_bridge' -Verdict $uiResult.Verdict -Reason $uiResult.Reason `
                        -Metrics $uiMetrics -Oracle $presentationCase.oracle))
        }
        [Console]::Out.WriteLine('RUN=live-stop-preservation')
        $stopCase = $caseById['live-stop-preservation']
        if ($null -eq $turnRun) {
            $cases.Add((New-CaseRow -Id $stopCase.id -Criterion $stopCase.criterion -Title $stopCase.title `
                        -Channel 'rpc_probe' -Verdict 'unmeasured' -Reason 'authenticated_profile_not_staged' `
                        -Metrics @{ profile_staged = $false } -Oracle $stopCase.oracle))
        } elseif (-not $turnRun.Ready) {
            $cases.Add((New-CaseRow -Id $stopCase.id -Criterion $stopCase.criterion -Title $stopCase.title `
                        -Channel 'rpc_probe' -Verdict 'setup_error' -Reason 'rpc_probe_unavailable' -Oracle $stopCase.oracle))
        } elseif (-not $turnRun.Completed) {
            $cases.Add((New-CaseRow -Id $stopCase.id -Criterion $stopCase.criterion -Title $stopCase.title `
                        -Channel 'rpc_probe' -Verdict 'unmeasured' -Reason 'turn_not_confirmed' `
                        -Metrics @{ prompt_completed = $false } -Oracle $stopCase.oracle))
        } else {
            $stopResult = Test-StopSink -Sink $turnRun.Sink
            $cases.Add((New-CaseRow -Id $stopCase.id -Criterion $stopCase.criterion -Title $stopCase.title `
                        -Channel 'rpc_probe' -Verdict $stopResult.Verdict -Reason $stopResult.Reason `
                        -Metrics $stopResult.Metrics -Oracle $stopCase.oracle))
        }
        $notes.Add('Headless live mode uses OMP RPC with --no-ui for headless and RPC UI bridge probes; interactive TTY TUI is not run.')
    } else {
        [Console]::Out.WriteLine('RUN=interactive-tui-journey')
        $sinkTui = Join-Path $ScratchPath 'live-sink-tui.jsonl'
        $interactive = Invoke-InteractiveTuiSession -OmpPath $OmpPath -FixtureRoot $fixture.Root -ProfileDir $profileDir `
            -ObserverBinary $BinaryPath -ProbePath $probePath -SinkPath $sinkTui
        $tuiSink = @(Read-LiveSink -Path $sinkTui)
        $guidanceCase = $caseById['live-guidance-honesty']
        [Console]::Out.WriteLine('RUN=live-guidance-honesty')
        $turnConfirmed = @($tuiSink | Where-Object { $_.kind -eq 'hook' -and $_.hook -eq 'turn_start' }).Count -gt 0
        $guidanceResult = Test-GuidanceSink -Sink $tuiSink -TurnConfirmed:$turnConfirmed
        if ($guidanceResult.Verdict -eq 'unmeasured' -and -not $turnConfirmed) {
            $guidanceResult.Reason = 'operator_journey_incomplete'
        }
        $cases.Add((New-CaseRow -Id $guidanceCase.id -Criterion $guidanceCase.criterion -Title $guidanceCase.title `
                    -Channel 'interactive_tty' -Verdict $guidanceResult.Verdict -Reason $guidanceResult.Reason `
                    -Metrics $guidanceResult.Metrics -Oracle $guidanceCase.oracle))
        $deliveryCase = $caseById['live-delivery-routing-channel']
        $cases.Add((New-CaseRow -Id $deliveryCase.id -Criterion $deliveryCase.criterion -Title $deliveryCase.title `
                    -Channel 'operator_journey' -Verdict 'unmeasured' -Reason 'real_caller_source_and_child_channel_required' `
                    -Metrics @{ real_cas_available = $false; live_child_channel_automated = $false } -Oracle $deliveryCase.oracle))
        [Console]::Out.WriteLine('RUN=live-presentation-parity')
        $presentationCase = $caseById['live-presentation-parity']
        if ($baselineResult.Verdict -ne 'pass') {
            $cases.Add((New-CaseRow -Id $presentationCase.id -Criterion $presentationCase.criterion -Title $presentationCase.title `
                        -Channel 'interactive_tty' -Verdict $baselineResult.Verdict -Reason ("baseline_" + $baselineResult.Reason) `
                        -Metrics $baselineResult.Metrics -Oracle $presentationCase.oracle))
        } else {
            $tuiPresentation = Test-TuiPresentation -Sink $tuiSink -BaselineDigests $baselineDigests -Views $views
            $cases.Add((New-CaseRow -Id $presentationCase.id -Criterion $presentationCase.criterion -Title $presentationCase.title `
                        -Channel 'interactive_tty' -Verdict $tuiPresentation.Verdict -Reason $tuiPresentation.Reason `
                        -Metrics $tuiPresentation.Metrics -Oracle $presentationCase.oracle))
        }
        [Console]::Out.WriteLine('RUN=live-stop-preservation')
        $stopCase = $caseById['live-stop-preservation']
        $stopResult = Test-StopSink -Sink $tuiSink
        if ($stopResult.Verdict -eq 'unmeasured') { $stopResult.Reason = 'operator_journey_incomplete' }
        $cases.Add((New-CaseRow -Id $stopCase.id -Criterion $stopCase.criterion -Title $stopCase.title `
                    -Channel 'interactive_tty' -Verdict $stopResult.Verdict -Reason $stopResult.Reason `
                    -Metrics $stopResult.Metrics -Oracle $stopCase.oracle))
        $notes.Add('Tui live mode requires an interactive console TTY; the operator drives the journey and only filtered probe metadata under -Scratch is evaluated (no transcript capture).')
        if ($interactive.TimedOut) { $notes.Add('interactive TUI session hit the launcher safety timeout and was terminated.') }
    }
    $notes.Add('Live delivery routing with a real caller source/CAS and real child spawn/cancel stays unmeasured by the launcher; it requires the documented operator journey and is never replaced by Replay or a mock.')
    $notes.Add('Replay mode is a distinct lower layer and is never accepted as Tui/Headless live evidence.')
    return New-AcceptanceReport -Mode $Mode -Layer 'live' -BinaryVersion $binaryInfo.Version -BinarySha256 $binaryInfo.Sha256 `
        -Toolchain $toolchain -Preconditions @($preconditions.ToArray()) -Fixture $fixtureInfo -Profile $profileInfo `
        -Cases @($cases.ToArray()) -PlannedCases $planned -Notes @($notes.ToArray())
}
