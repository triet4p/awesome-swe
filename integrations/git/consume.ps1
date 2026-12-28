[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Binary,
    [Parameter(Mandatory)][string]$Root,
    [string]$SignalPath = $env:AW_SWE_GIT_SIGNAL_PATH
)

$ErrorActionPreference = 'Stop'
$script:Git = (Get-Command git -ErrorAction Stop).Source
$script:Root = [System.IO.Path]::GetFullPath($Root)
$binaryPath = [System.IO.Path]::GetFullPath($Binary)
if (-not (Test-Path -LiteralPath $script:Root -PathType Container)) {
    throw 'The caller-selected trusted Git root is unavailable.'
}
if (-not (Test-Path -LiteralPath $binaryPath -PathType Leaf)) {
    throw 'The caller-selected observer binary is unavailable.'
}

function Invoke-RootGit {
    param([Parameter(Mandatory)][string[]]$Arguments)
    $output = & $script:Git -C $script:Root @Arguments 2>$null
    if ($LASTEXITCODE -ne 0) {
        throw 'The caller-selected trusted root could not provide Git identity.'
    }
    $text = $output -join "`n"
    return $text.TrimEnd([char[]]@("`r", "`n"))
}

function Get-GitObjectFingerprint {
    param(
        [Parameter(Mandatory)][string]$Value,
        [Parameter(Mandatory)][ValidateSet('sha1', 'sha256')][string]$Format
    )
    $content = [System.Text.Encoding]::UTF8.GetBytes($Value)
    $header = [System.Text.Encoding]::ASCII.GetBytes("blob $($content.Length)`0")
    $blob = [byte[]]::new($header.Length + $content.Length)
    [System.Array]::Copy($header, 0, $blob, 0, $header.Length)
    [System.Array]::Copy($content, 0, $blob, $header.Length, $content.Length)
    $algorithm = if ($Format -eq 'sha1') {
        [System.Security.Cryptography.SHA1]::Create()
    }
    else {
        [System.Security.Cryptography.SHA256]::Create()
    }
    try {
        $digest = [System.BitConverter]::ToString($algorithm.ComputeHash($blob)).Replace('-', '').ToLowerInvariant()
        return "$Format`:$digest"
    }
    finally {
        $algorithm.Dispose()
    }
}

function Get-RootFingerprints {
    $format = (Invoke-RootGit @('rev-parse', '--show-object-format')).Trim()
    if ($format -notin @('sha1', 'sha256')) {
        throw 'The trusted Git root uses an unsupported object format.'
    }
    $repositoryPath = Invoke-RootGit @('rev-parse', '--path-format=absolute', '--git-common-dir')
    $worktreePath = Invoke-RootGit @('rev-parse', '--path-format=absolute', '--git-dir')
    return [pscustomobject]@{
        repository = Get-GitObjectFingerprint $repositoryPath $format
        worktree = Get-GitObjectFingerprint $worktreePath $format
    }
}

function Get-Sha256String {
    param([AllowEmptyString()][string]$Value)
    $algorithm = [System.Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($Value)
        return [System.BitConverter]::ToString($algorithm.ComputeHash($bytes)).Replace('-', '').ToLowerInvariant()
    }
    finally {
        $algorithm.Dispose()
    }
}

function Test-SignalRecord {
    param([Parameter(Mandatory)][object]$Record)
    if ($Record.protocol -cne 'aw-swe-git-signal/1' -or
        $Record.signal -cne 'post_commit' -or
        $Record.signal_source -cne 'git_post_commit' -or
        $Record.hint -cne 'reconcile_required' -or
        $Record.completeness -notin @('hints_only', 'missing')) {
        return $false
    }
    $validOid = $Record.head_oid -ceq 'unknown' -or
        $Record.head_oid -match '^(?:[0-9a-f]{40}|[0-9a-f]{64})$'
    $validRef = $Record.head_ref -is [string] -and $Record.head_ref.Length -gt 0 -and
        $Record.head_ref.Length -le 1024 -and -not $Record.head_ref.Contains("`n") -and
        -not $Record.head_ref.Contains("`r")
    $validRepository = $Record.repository_fingerprint -ceq 'unknown' -or
        $Record.repository_fingerprint -match '^(?:sha1:[0-9a-f]{40}|sha256:[0-9a-f]{64})$'
    $validWorktree = $Record.worktree_fingerprint -ceq 'unknown' -or
        $Record.worktree_fingerprint -match '^(?:sha1:[0-9a-f]{40}|sha256:[0-9a-f]{64})$'
    return $validOid -and $validRef -and $validRepository -and $validWorktree
}

function Read-Signals {
    param([AllowEmptyString()][string]$Path)
    $gaps = [System.Collections.Generic.List[string]]::new()
    $records = [System.Collections.Generic.List[object]]::new()
    $status = 'read'
    if ([string]::IsNullOrWhiteSpace($Path)) {
        return [pscustomobject]@{ status = 'unconfigured'; records = @(); gaps = @('signal_path_unconfigured') }
    }
    $fullPath = [System.IO.Path]::GetFullPath($Path)
    if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf)) {
        return [pscustomobject]@{ status = 'missing'; records = @(); gaps = @('signal_file_missing') }
    }
    if ((Get-Item -LiteralPath $fullPath).Length -gt 4MB) {
        return [pscustomobject]@{ status = 'oversized'; records = @(); gaps = @('signal_file_oversized') }
    }

    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    try {
        $lines = [System.IO.File]::ReadAllLines($fullPath, [System.Text.UTF8Encoding]::new($false, $true))
    }
    catch {
        return [pscustomobject]@{ status = 'invalid'; records = @(); gaps = @('signal_file_unreadable') }
    }
    foreach ($line in $lines) {
        if ([string]::IsNullOrWhiteSpace($line)) {
            continue
        }
        if ([System.Text.Encoding]::UTF8.GetByteCount($line) -gt 1024) {
            $gaps.Add('signal_record_oversized')
            continue
        }
        try {
            $record = $line | ConvertFrom-Json -ErrorAction Stop
        }
        catch {
            $gaps.Add('signal_record_invalid')
            continue
        }
        if (-not (Test-SignalRecord $record)) {
            $gaps.Add('signal_record_invalid')
            continue
        }
        $key = "$($record.repository_fingerprint)|$($record.worktree_fingerprint)|$($record.head_ref)|$($record.head_oid)"
        if ($seen.Add($key)) {
            $records.Add($record)
        }
    }
    if ($records.Count -eq 0 -and $gaps.Count -eq 0) {
        $gaps.Add('signal_file_empty')
        $status = 'empty'
    }
    if ($records.Count -gt 128) {
        $records = [System.Collections.Generic.List[object]]::new([object[]]@($records | Select-Object -Last 128))
        $gaps.Add('signal_batch_truncated')
        $status = 'truncated'
    }
    return [pscustomobject]@{ status = $status; records = $records.ToArray(); gaps = $gaps.ToArray() }
}

function New-ReconcileEnvelope {
    param(
        [Parameter(Mandatory)][int]$Sequence,
        [Parameter(Mandatory)][string]$EventId,
        [Parameter(Mandatory)][string]$RepositoryFingerprint,
        [Parameter(Mandatory)][string]$WorktreeFingerprint,
        [Parameter(Mandatory)][string]$Completeness,
        [Parameter(Mandatory)][string]$UnavailableReason
    )
    return [ordered]@{
        protocol = 'aw-swe-observer/1'
        message_type = 'observation'
        request_id = "git-request-$EventId"
        producer_id = 'aw-swe-git-signal-consumer'
        capabilities = [ordered]@{
            required = @('observer.events.v1')
            optional = @()
            readiness = 'degraded'
            limitations = @('git_signal_snapshot_not_captured')
        }
        context = [ordered]@{
            context_id = $RepositoryFingerprint
            worktree = [ordered]@{
                worktree_id = $WorktreeFingerprint
                view = 'worktree'
            }
        }
        session = [ordered]@{
            session_id = "git-signal-$WorktreeFingerprint"
            actor = [ordered]@{
                actor_id = 'git-hook'
                role = 'git_signal'
            }
        }
        delivery = [ordered]@{
            delivery_id = "git-delivery-$EventId"
            attempt = 1
        }
        event = [ordered]@{
            event_id = $EventId
            sequence = $Sequence
            generation = 1
            kind = 'reconcile_required'
            path_hints = @()
            completeness = $Completeness
        }
        snapshot = [ordered]@{
            generation = 1
            state = 'missing'
            unavailable_reason = $UnavailableReason
        }
        extensions = [ordered]@{}
    }
}

$rootFingerprints = Get-RootFingerprints
$signalRead = Read-Signals $SignalPath
$records = @($signalRead.records)
$consumerGaps = [System.Collections.Generic.List[string]]::new()
foreach ($gap in $signalRead.gaps) {
    if (-not $consumerGaps.Contains($gap)) {
        $consumerGaps.Add($gap)
    }
}

$rootMatches = $true
foreach ($record in $records) {
    if ($record.repository_fingerprint -cne $rootFingerprints.repository -or
        $record.worktree_fingerprint -cne $rootFingerprints.worktree) {
        $rootMatches = $false
        break
    }
}
if (-not $rootMatches) {
    $records = @()
    $consumerGaps.Add('signal_worktree_mismatch')
    $signalRead.status = 'mismatched'
}

foreach ($record in $records) {
    if ($record.head_oid -ceq 'unknown') {
        $consumerGaps.Add('signal_commit_oid_unavailable')
    }
}
$hasGapEnvelope = $consumerGaps.Count -gt 0
$recordLimit = if ($hasGapEnvelope) { 127 } else { 128 }
if ($records.Count -gt $recordLimit) {
    $records = @($records | Select-Object -Last $recordLimit)
    if (-not $consumerGaps.Contains('signal_batch_truncated')) {
        $consumerGaps.Add('signal_batch_truncated')
    }
    $signalRead.status = 'truncated'
}

$envelopes = [System.Collections.Generic.List[object]]::new()
$signalsForOutput = [System.Collections.Generic.List[object]]::new()
$sequence = 0
foreach ($record in $records) {
    $sequence++
    $identityMaterial = "$($record.repository_fingerprint)`n$($record.worktree_fingerprint)`n$($record.head_ref)`n$($record.head_oid)"
    $eventId = 'git-post-commit-' + (Get-Sha256String $identityMaterial)
    $envelopes.Add((New-ReconcileEnvelope $sequence $eventId $rootFingerprints.repository $rootFingerprints.worktree 'missing' 'git_signal_only'))
    $signalsForOutput.Add([ordered]@{
        captured_head_oid = $record.head_oid
        captured_head_ref = $record.head_ref
        completeness = $record.completeness
        repository_fingerprint = $record.repository_fingerprint
        worktree_fingerprint = $record.worktree_fingerprint
    })
}
if ($consumerGaps.Count -gt 0) {
    $sequence++
    $gapId = 'git-consumer-gap-' + (Get-Sha256String (($consumerGaps -join '|') + "`n" + $rootFingerprints.worktree))
    $gapCompleteness = if ($consumerGaps.Contains('signal_batch_truncated')) { 'truncated' } else { 'missing' }
    $unavailableReason = if ($gapCompleteness -eq 'truncated') { 'signal_history_truncated' } else { 'git_signal_unavailable' }
    $envelopes.Add((New-ReconcileEnvelope $sequence $gapId $rootFingerprints.repository $rootFingerprints.worktree $gapCompleteness $unavailableReason))
}

$batchLines = [System.Collections.Generic.List[string]]::new()
$batchLines.Add('{"protocol":"aw-swe-observer-batch/1","message_type":"batch","flush":true}')
foreach ($envelope in $envelopes) {
    $batchLines.Add((ConvertTo-Json -InputObject $envelope -Depth 8 -Compress))
}
$batch = [string]::Join("`n", $batchLines) + "`n"
if ([System.Text.Encoding]::UTF8.GetByteCount($batch) -gt 4MB) {
    throw 'The bounded observer batch exceeded its protocol byte limit.'
}
$startInfo = [System.Diagnostics.ProcessStartInfo]::new()
$startInfo.FileName = $binaryPath
$startInfo.UseShellExecute = $false
$startInfo.CreateNoWindow = $true
$startInfo.RedirectStandardInput = $true
$startInfo.RedirectStandardOutput = $true
$startInfo.RedirectStandardError = $true
$startInfo.ArgumentList.Add('observer')
$startInfo.ArgumentList.Add('batch')
$startInfo.ArgumentList.Add('--root')
$startInfo.ArgumentList.Add($script:Root)
$process = [System.Diagnostics.Process]::new()
$process.StartInfo = $startInfo
try {
    if (-not $process.Start()) {
        throw 'The trusted observer process did not start.'
    }
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    $batchBytes = [System.Text.UTF8Encoding]::new($false).GetBytes($batch)
    $process.StandardInput.BaseStream.Write($batchBytes, 0, $batchBytes.Length)
    $process.StandardInput.Close()
    $process.WaitForExit()
    $observerText = $stdoutTask.GetAwaiter().GetResult()
    $observerErrorText = $stderrTask.GetAwaiter().GetResult()
    $observerExit = $process.ExitCode
}
finally {
    $process.Dispose()
}
if ($observerExit -ne 0) {
    $failureKind = if ($observerErrorText -match 'invalid observer batch input') {
        'invalid_batch'
    }
    elseif ($observerErrorText -match 'current Git snapshot unavailable under trusted root') {
        'git_snapshot_unavailable'
    }
    else {
        'observer_endpoint_failed'
    }
    throw "The trusted observer endpoint failed with $failureKind (exit $observerExit)."
}
try {
    $observer = $observerText | ConvertFrom-Json -ErrorAction Stop
}
catch {
    throw 'The observer endpoint did not return filtered JSON metadata.'
}
if ($observer.git_observation_status -cne 'freshly_reconciled') {
    throw 'The observer endpoint did not return a fresh Git snapshot.'
}
if ($observer.events.Count -ne $envelopes.Count) {
    throw 'The observer endpoint did not acknowledge every bounded reconcile envelope.'
}

$currentHead = $observer.git.head_oid
$currentHeadMatches = $false
for ($index = 0; $index -lt $signalsForOutput.Count; $index++) {
    $capturedOid = $signalsForOutput[$index].captured_head_oid
    $status = if ($capturedOid -ceq 'unknown') {
        'unavailable'
    }
    elseif ($capturedOid -ceq $currentHead) {
        $currentHeadMatches = $true
        'matches_current_head'
    }
    else {
        'drift'
    }
    $signalsForOutput[$index]['current_head_oid'] = $currentHead
    $signalsForOutput[$index]['captured_oid_status'] = $status
    $signalsForOutput[$index]['observer_delivery'] = $observer.events[$index].delivery_result
    $signalsForOutput[$index]['observer_identity'] = $observer.events[$index].reported_git_identity
}
if ($signalsForOutput.Count -gt 0 -and -not $currentHeadMatches -and
    -not $consumerGaps.Contains('current_head_not_signaled')) {
    $consumerGaps.Add('current_head_not_signaled')
}

$result = [ordered]@{
    schema = 'aw-swe-git-consumer/1'
    result = 'freshly_reconciled'
    signal_file_status = $signalRead.status
    signal_count = $signalsForOutput.Count
    consumer_gaps = $consumerGaps.ToArray()
    current_head_signal_status = if ($signalsForOutput.Count -eq 0) { 'no_signal' } elseif ($currentHeadMatches) { 'matched' } else { 'unmatched' }
    signals = $signalsForOutput.ToArray()
    observer = [ordered]@{
        git_observation_status = $observer.git_observation_status
        continuity_status = $observer.continuity_status
        gap_reason = $observer.gap_reason
        git = $observer.git
        events = $observer.events
        reconciliation_reasons = $observer.reconciliation_reasons
        dirty_hint_count = $observer.dirty_hint_count
        source_boundary_count = $observer.source_boundary_count
    }
}
ConvertTo-Json -InputObject $result -Depth 12 -Compress
