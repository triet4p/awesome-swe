[CmdletBinding()]
param(
    [string]$Binary,
    [string]$EvidencePath
)

$ErrorActionPreference = 'Stop'
$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$git = (Get-Command git -ErrorAction Stop).Source
if ([string]::IsNullOrWhiteSpace($Binary)) {
    $Binary = Join-Path $repoRoot 'target\debug\aw-swe.exe'
}
$Binary = [System.IO.Path]::GetFullPath($Binary)
if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) {
    throw 'Build swe-cli first or pass -Binary with an existing aw-swe executable.'
}

$script:Git = $git
$script:Binary = $Binary
$script:Repo = $null
$script:Consumer = Join-Path $PSScriptRoot '..\consume.ps1'
$script:SignalPath = $null
$previousSignalPath = $env:AW_SWE_GIT_SIGNAL_PATH
$runRoot = Join-Path (Join-Path $repoRoot '.tmp\m1-omp-pilot') ('git-signal-' + [guid]::NewGuid().ToString('N'))
$createdRunRoot = $false

function Assert-Equal {
    param(
        [Parameter(Mandatory)][object]$Actual,
        [Parameter(Mandatory)][object]$Expected,
        [Parameter(Mandatory)][string]$Message
    )
    if ($Actual -cne $Expected) {
        throw "$Message (expected '$Expected', observed '$Actual')."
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

function Get-DirectoryDigest {
    param([Parameter(Mandatory)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Container)) {
        return 'missing'
    }
    $rows = @(
        Get-ChildItem -LiteralPath $Path -File -Force | Sort-Object Name | ForEach-Object {
            $digest = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
            "$($_.Name):$digest"
        }
    )
    return Get-Sha256String ($rows -join "`n")
}

function Invoke-FixtureGit {
    param([Parameter(Mandatory)][string[]]$Arguments)
    $output = & $script:Git -C $script:Repo @Arguments 2>&1
    $exitCode = $LASTEXITCODE
    if ($exitCode -ne 0) {
        throw "Fixture Git operation failed with exit $exitCode."
    }
    return ($output -join "`n")
}

function Get-CommitOid {
    return (Invoke-FixtureGit @('rev-parse', '--verify', 'HEAD^{commit}')).Trim()
}

function Get-IndexObjectId {
    $indexPath = (Invoke-FixtureGit @('rev-parse', '--git-path', 'index')).Trim()
    return (Invoke-FixtureGit @('hash-object', '--', $indexPath)).Trim()
}

function Get-Signals {
    param([Parameter(Mandatory)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return @()
    }
    $records = [System.Collections.Generic.List[object]]::new()
    foreach ($line in [System.IO.File]::ReadAllLines($Path)) {
        if ([string]::IsNullOrWhiteSpace($line)) {
            continue
        }
        if ([System.Text.Encoding]::UTF8.GetByteCount($line) -gt 1024) {
            throw 'A post-commit signal exceeded the fixture record bound.'
        }
        try {
            $records.Add(($line | ConvertFrom-Json -ErrorAction Stop))
        }
        catch {
            throw 'The hook did not append valid JSON metadata.'
        }
    }
    return $records.ToArray()
}

function Assert-Signal {
    param(
        [Parameter(Mandatory)][object]$Signal,
        [Parameter(Mandatory)][string]$Oid,
        [Parameter(Mandatory)][string]$Ref
    )
    Assert-Equal $Signal.protocol 'aw-swe-git-signal/1' 'Signal protocol did not match'
    Assert-Equal $Signal.signal 'post_commit' 'Signal kind did not match'
    Assert-Equal $Signal.signal_source 'git_post_commit' 'Signal source did not match'
    Assert-Equal $Signal.head_oid $Oid 'Signal did not retain the OID captured at commit time'
    Assert-Equal $Signal.head_ref $Ref 'Signal did not retain the commit ref'
    Assert-Equal $Signal.hint 'reconcile_required' 'Signal did not request a bounded reconciliation'
    Assert-Equal $Signal.completeness 'hints_only' 'Fixture identity should be complete but remain a hint'
    if ($Signal.repository_fingerprint -notmatch '^(sha1:[0-9a-f]{40}|sha256:[0-9a-f]{64})$') {
        throw 'Repository identity was not fingerprinted or explicitly available in the fixture.'
    }
    if ($Signal.worktree_fingerprint -notmatch '^(sha1:[0-9a-f]{40}|sha256:[0-9a-f]{64})$') {
        throw 'Worktree identity was not fingerprinted or explicitly available in the fixture.'
    }
}

function Invoke-GitConsumer {
    $output = & $script:Consumer -Binary $script:Binary -Root $script:Repo -SignalPath $script:SignalPath 2>&1
    try {
        $result = ($output -join "`n") | ConvertFrom-Json -ErrorAction Stop
    }
    catch {
        throw 'Git signal consumer did not return filtered JSON metadata.'
    }
    Assert-Equal $result.result 'freshly_reconciled' 'Git signal consumer did not return a fresh observer snapshot'
    Assert-Equal $result.observer.git_observation_status 'freshly_reconciled' 'Observer did not capture a fresh Git snapshot'
    Assert-Equal $result.observer.gap_reason 'history_unavailable' 'Observer must leave cross-invocation history unknown'
    return $result
}

function Get-ObserverView {
    param(
        [Parameter(Mandatory)][object]$Snapshot,
        [Parameter(Mandatory)][string]$Name
    )
    $matches = @($Snapshot.observer.git.views | Where-Object { $_.view -ceq $Name })
    if ($matches.Count -ne 1) {
        throw "Observer did not return exactly one '$Name' view."
    }
    return $matches[0]
}

function Assert-ReconciledInventory {
    param(
        [Parameter(Mandatory)][object]$Snapshot,
        [Parameter(Mandatory)][string]$ExpectedHead,
        [Parameter(Mandatory)][int]$ExpectedEntries
    )
    Assert-Equal $Snapshot.observer.git.head_oid $ExpectedHead 'Observer did not report the current HEAD OID'
    Assert-Equal $Snapshot.observer.git.index_oid (Get-IndexObjectId) 'Observer did not report the current index fingerprint'
    foreach ($name in @('head', 'index', 'worktree')) {
        $view = Get-ObserverView $Snapshot $name
        Assert-Equal $view.entry_count $ExpectedEntries "Observer $name inventory count did not match Git"
    }
}

function Set-FixtureContent {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Content
    )
    [System.IO.File]::WriteAllText(
        $Path,
        "$Content`n",
        [System.Text.UTF8Encoding]::new($false)
    )
}

try {
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $runRoot) | Out-Null
    New-Item -ItemType Directory -Path $runRoot | Out-Null
    $createdRunRoot = $true
    $script:Repo = Join-Path $runRoot 'repo'
    $template = Join-Path $runRoot 'empty-template'
    $hooks = Join-Path $runRoot 'hooks'
    $signalPath = Join-Path $runRoot 'post-commit.jsonl'
    $script:SignalPath = $signalPath
    $sample = Join-Path $script:Repo 'sample.txt'
    $postCommit = Join-Path $hooks 'post-commit'
    $disabledHook = Join-Path $hooks 'post-commit.disabled'
    New-Item -ItemType Directory -Force -Path $script:Repo, $template, $hooks | Out-Null

    $initOutput = & $script:Git init --quiet "--template=$template" --initial-branch=main $script:Repo 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw 'Could not initialize the isolated native Git fixture.'
    }
    $defaultHooks = Join-Path $script:Repo '.git\hooks'
    $defaultHooksBefore = Get-DirectoryDigest $defaultHooks
    Invoke-FixtureGit @('config', '--local', 'user.name', 'Git Signal Fixture') | Out-Null
    Invoke-FixtureGit @('config', '--local', 'user.email', 'fixture@example.invalid') | Out-Null
    Invoke-FixtureGit @('config', '--local', 'commit.gpgsign', 'false') | Out-Null
    Invoke-FixtureGit @('config', '--local', 'core.hooksPath', $hooks) | Out-Null
    $env:AW_SWE_GIT_SIGNAL_PATH = $signalPath

    Set-FixtureContent $sample 'baseline'
    Invoke-FixtureGit @('add', '--', 'sample.txt') | Out-Null
    Invoke-FixtureGit @('commit', '--quiet', '-m', 'fixture no-hook commit') | Out-Null
    $noHookOid = Get-CommitOid
    if (Test-Path -LiteralPath $signalPath) {
        throw 'A commit with an empty pilot hook directory unexpectedly produced a signal.'
    }
    $noHookBoundary = Invoke-GitConsumer
    Assert-ReconciledInventory $noHookBoundary $noHookOid 1
    Assert-Equal $noHookBoundary.signal_count 0 'No-hook boundary fabricated a commit signal'
    if ($noHookBoundary.consumer_gaps -notcontains 'signal_file_missing' -or
        $noHookBoundary.observer.events.Count -ne 1 -or
        $noHookBoundary.observer.events[0].intent -cne 'reconcile_required') {
        throw 'No-hook boundary did not send a truthful reconcile-required gap through observer.'
    }

    [System.IO.File]::WriteAllText(
        $postCommit,
        "#!/bin/sh`nexit 1`n",
        [System.Text.UTF8Encoding]::new($false)
    )
    Set-FixtureContent $sample 'failing-hook'
    Invoke-FixtureGit @('add', '--', 'sample.txt') | Out-Null
    Invoke-FixtureGit @('commit', '--quiet', '-m', 'fixture failing hook commit') | Out-Null
    $failingHookOid = Get-CommitOid
    Assert-Equal (Test-Path -LiteralPath $signalPath) $false 'A failing hook unexpectedly wrote a signal'
    $failingHookBoundary = Invoke-GitConsumer
    Assert-ReconciledInventory $failingHookBoundary $failingHookOid 1
    Assert-Equal $failingHookBoundary.signal_count 0 'Nonzero hook failure fabricated a commit signal'
    if ($failingHookBoundary.consumer_gaps -notcontains 'signal_file_missing') {
        throw 'Nonzero hook failure did not remain an explicit missing-signal gap.'
    }

    $hookSource = Join-Path $PSScriptRoot '..\post-commit'
    $hookText = [System.IO.File]::ReadAllText($hookSource).Replace("`r`n", "`n").Replace("`r", "`n")
    Remove-Item -LiteralPath $postCommit
    [System.IO.File]::WriteAllText($postCommit, $hookText, [System.Text.UTF8Encoding]::new($false))
    $configBefore = Get-Sha256String (Invoke-FixtureGit @('config', '--local', '--list'))
    $ownedHookBefore = (Get-FileHash -LiteralPath $postCommit -Algorithm SHA256).Hash.ToLowerInvariant()

    Set-FixtureContent $sample 'commit-a'
    Invoke-FixtureGit @('add', '--', 'sample.txt') | Out-Null
    Invoke-FixtureGit @('commit', '--quiet', '-m', 'fixture commit A') | Out-Null
    $commitA = Get-CommitOid

    Invoke-FixtureGit @('switch', '--quiet', '--create', 'signal-branch') | Out-Null
    Set-FixtureContent $sample 'commit-b'
    Invoke-FixtureGit @('add', '--', 'sample.txt') | Out-Null
    Invoke-FixtureGit @('commit', '--quiet', '-m', 'fixture commit B') | Out-Null
    $commitB = Get-CommitOid

    $signals = @(Get-Signals $signalPath)
    Assert-Equal $signals.Count 2 'Commit A and B should each have one signal before consumption'
    Assert-Signal $signals[0] $commitA 'refs/heads/main'
    Assert-Signal $signals[1] $commitB 'refs/heads/signal-branch'
    $commitBatch = Invoke-GitConsumer
    Assert-ReconciledInventory $commitBatch $commitB 1
    Assert-Equal $commitBatch.signal_count 2 'Consumer did not preserve both deferred commit signals'
    Assert-Equal $commitBatch.signals[0].captured_head_oid $commitA 'Consumer rewrote old commit A OID'
    Assert-Equal $commitBatch.signals[0].captured_oid_status 'drift' 'Consumer did not compare old commit A with current HEAD'
    Assert-Equal $commitBatch.signals[1].captured_head_oid $commitB 'Consumer did not retain commit B OID'
    Assert-Equal $commitBatch.signals[1].captured_oid_status 'matches_current_head' 'Consumer did not match commit B to current HEAD'
    if ($commitBatch.observer.events.Count -ne 2 -or
        $commitBatch.observer.events[0].intent -cne 'reconcile_required' -or
        $commitBatch.observer.events[0].delivery_result -cne 'recorded' -or
        $commitBatch.observer.events[0].reported_git_identity -cne 'unavailable' -or
        $commitBatch.observer.reconciliation_reasons -notcontains 'producer_requested_reconciliation') {
        throw 'Commit signals did not cross the existing observer reconciliation contract.'
    }
    $signalsAfterConsume = @(Get-Signals $signalPath)
    Assert-Equal $signalsAfterConsume[0].head_oid $commitA 'Consumer changed the retained commit A signal'
    Assert-Equal $signalsAfterConsume[1].head_oid $commitB 'Consumer changed the retained commit B signal'

    $missingSignalPath = Join-Path (Join-Path $runRoot 'missing-parent') 'post-commit.jsonl'
    $env:AW_SWE_GIT_SIGNAL_PATH = $missingSignalPath
    Set-FixtureContent $sample 'signal-write-failure'
    Invoke-FixtureGit @('add', '--', 'sample.txt') | Out-Null
    Invoke-FixtureGit @('commit', '--quiet', '-m', 'fixture unwritable signal path') | Out-Null
    $writeFailureOid = Get-CommitOid
    Assert-Equal (Test-Path -LiteralPath $missingSignalPath) $false 'The hook unexpectedly created a missing parent directory'
    Assert-Equal @(Get-Signals $signalPath).Count 2 'An unwriteable signal path changed the existing signal history'
    $env:AW_SWE_GIT_SIGNAL_PATH = $signalPath
    $writeFailureBoundary = Invoke-GitConsumer
    Assert-ReconciledInventory $writeFailureBoundary $writeFailureOid 1
    if ($writeFailureBoundary.consumer_gaps -notcontains 'current_head_not_signaled') {
        throw 'Signal append failure did not surface the current-head mismatch.'
    }

    Move-Item -LiteralPath $postCommit -Destination $disabledHook
    Set-FixtureContent $sample 'missed-hook'
    Invoke-FixtureGit @('add', '--', 'sample.txt') | Out-Null
    Invoke-FixtureGit @('commit', '--quiet', '-m', 'fixture missed hook commit') | Out-Null
    $missedHookOid = Get-CommitOid
    Move-Item -LiteralPath $disabledHook -Destination $postCommit
    Assert-Equal @(Get-Signals $signalPath).Count 2 'A commit without the hook unexpectedly produced a signal'

    $missedSnapshot = Invoke-GitConsumer
    Assert-ReconciledInventory $missedSnapshot $missedHookOid 1
    if ($missedSnapshot.consumer_gaps -notcontains 'current_head_not_signaled') {
        throw 'Missed hook did not become an explicit current-head signal gap.'
    }
    $missedWorktreeDigest = (Get-ObserverView $missedSnapshot 'worktree').entries_sha256

    Set-FixtureContent $sample 'shell-edit'
    if ([string]::IsNullOrWhiteSpace((Invoke-FixtureGit @('status', '--porcelain')))) {
        throw 'The fixture shell edit was not visible to Git before reconciliation.'
    }
    $shellSnapshot = Invoke-GitConsumer
    Assert-ReconciledInventory $shellSnapshot $missedHookOid 1
    Assert-Equal $shellSnapshot.observer.git.index_oid $missedSnapshot.observer.git.index_oid 'Shell edit unexpectedly changed the index snapshot'
    $shellWorktreeDigest = (Get-ObserverView $shellSnapshot 'worktree').entries_sha256
    if ($shellWorktreeDigest -ceq $missedWorktreeDigest) {
        throw 'Fresh observer boundary did not distinguish the shell-edited worktree view.'
    }

    Invoke-FixtureGit @('add', '--', 'sample.txt') | Out-Null
    Invoke-FixtureGit @('commit', '--quiet', '-m', 'fixture shell edit commit') | Out-Null
    $shellCommitOid = Get-CommitOid
    $signals = @(Get-Signals $signalPath)
    Assert-Equal $signals.Count 3 'A later successful signal should follow the two captured commit signals'
    Assert-Signal $signals[2] $shellCommitOid 'refs/heads/signal-branch'
    $shellCommitBatch = Invoke-GitConsumer
    Assert-ReconciledInventory $shellCommitBatch $shellCommitOid 1
    Assert-Equal $shellCommitBatch.current_head_signal_status 'matched' 'New commit signal did not match fresh observer HEAD'
    Assert-Equal $shellCommitBatch.signals[2].captured_head_oid $shellCommitOid 'Consumer rewrote the latest commit OID'

    Invoke-FixtureGit @('switch', '--quiet', 'main') | Out-Null
    $checkoutSnapshot = Invoke-GitConsumer
    Assert-ReconciledInventory $checkoutSnapshot $commitA 1
    Assert-Equal $checkoutSnapshot.signals[0].captured_oid_status 'matches_current_head' 'Checkout did not match retained commit A signal'
    Assert-Equal $checkoutSnapshot.signals[1].captured_oid_status 'drift' 'Checkout did not preserve commit B as a historical signal'
    Assert-Equal $checkoutSnapshot.signals[2].captured_oid_status 'drift' 'Checkout did not preserve the later commit as a historical signal'
    $mainRef = (Invoke-FixtureGit @('symbolic-ref', '-q', 'HEAD')).Trim()
    Assert-Equal $mainRef 'refs/heads/main' 'Checkout did not select the caller-created main ref'
    $checkoutTree = (Invoke-FixtureGit @('rev-parse', 'HEAD^{tree}')).Trim()
    $indexTree = (Invoke-FixtureGit @('write-tree')).Trim()
    $indexMatchesCheckout = $checkoutTree -ceq $indexTree
    Assert-Equal $indexMatchesCheckout $true 'Fixture index did not match the checked-out commit'
    $featureRefOid = (Invoke-FixtureGit @('rev-parse', 'refs/heads/signal-branch')).Trim()
    Assert-Equal $featureRefOid $shellCommitOid 'Feature ref did not retain the caller-created commit'
    Assert-Equal (Invoke-FixtureGit @('config', '--local', '--get', 'core.hooksPath')).Trim() ([System.IO.Path]::GetFullPath($hooks)) 'Fixture local hooks path changed unexpectedly'

    $configAfter = Get-Sha256String (Invoke-FixtureGit @('config', '--local', '--list'))
    $defaultHooksAfter = Get-DirectoryDigest $defaultHooks
    $ownedHookAfter = (Get-FileHash -LiteralPath $postCommit -Algorithm SHA256).Hash.ToLowerInvariant()
    Assert-Equal $configAfter $configBefore 'Fixture local config changed during commit or reconciliation'
    Assert-Equal $defaultHooksAfter $defaultHooksBefore 'Git init hook files changed during fixture operations'
    Assert-Equal $ownedHookAfter $ownedHookBefore 'Pilot-owned hook contents changed during fixture operations'
    Assert-Equal (Test-Path -LiteralPath $runRoot) $true 'Fixture scratch disappeared before isolated checks completed'

    $evidence = [ordered]@{
        schema = 'git-post-commit-fixture-evidence/v1'
        result = 'passed'
        commit_outcomes = [ordered]@{
            no_hook = 'success'
            nonzero_post_commit_hook = 'success'
            signal_append_failure = 'success'
        }
        end_to_end_consumer = [ordered]@{
            no_hook_boundary_head = $noHookBoundary.observer.git.head_oid
            no_hook_signal_gap = $noHookBoundary.consumer_gaps
            failing_hook_boundary_head = $failingHookBoundary.observer.git.head_oid
            failing_hook_signal_gap = $failingHookBoundary.consumer_gaps
            commit_a_b_delivery_count = $commitBatch.observer.events.Count
            commit_a_status = $commitBatch.signals[0].captured_oid_status
            commit_b_status = $commitBatch.signals[1].captured_oid_status
            write_failure_gap = $writeFailureBoundary.consumer_gaps
            missed_hook_gap = $missedSnapshot.consumer_gaps
            shell_edit_gap = $shellSnapshot.consumer_gaps
            shell_commit_status = $shellCommitBatch.current_head_signal_status
            checkout_statuses = @($checkoutSnapshot.signals | ForEach-Object { $_.captured_oid_status })
        }
        retained_signals = @(
            [ordered]@{
                head_oid = $signals[0].head_oid
                head_ref = $signals[0].head_ref
                repository_fingerprint = $signals[0].repository_fingerprint
                worktree_fingerprint = $signals[0].worktree_fingerprint
            },
            [ordered]@{
                head_oid = $signals[1].head_oid
                head_ref = $signals[1].head_ref
                repository_fingerprint = $signals[1].repository_fingerprint
                worktree_fingerprint = $signals[1].worktree_fingerprint
            },
            [ordered]@{
                head_oid = $signals[2].head_oid
                head_ref = $signals[2].head_ref
                repository_fingerprint = $signals[2].repository_fingerprint
                worktree_fingerprint = $signals[2].worktree_fingerprint
            }
        )
        commit_time_oid_match = [ordered]@{
            expected_a = $commitA
            captured_a = $signals[0].head_oid
            expected_b = $commitB
            captured_b = $signals[1].head_oid
            all_match = ($signals[0].head_oid -ceq $commitA -and $signals[1].head_oid -ceq $commitB)
        }
        missed_hook_boundary = [ordered]@{
            commit_oid = $missedHookOid
            observer_status = $missedSnapshot.observer.git_observation_status
            gap_reason = $missedSnapshot.observer.gap_reason
            head_oid = $missedSnapshot.observer.git.head_oid
            index_oid = $missedSnapshot.observer.git.index_oid
            view_entry_counts = [ordered]@{
                head = (Get-ObserverView $missedSnapshot 'head').entry_count
                index = (Get-ObserverView $missedSnapshot 'index').entry_count
                worktree = (Get-ObserverView $missedSnapshot 'worktree').entry_count
            }
        }
        shell_edit_boundary = [ordered]@{
            commit_oid_before_shell_edit = $missedHookOid
            observer_status = $shellSnapshot.observer.git_observation_status
            gap_reason = $shellSnapshot.observer.gap_reason
            head_oid = $shellSnapshot.observer.git.head_oid
            index_oid = $shellSnapshot.observer.git.index_oid
            worktree_view_changed = ($shellWorktreeDigest -cne $missedWorktreeDigest)
            view_entry_counts = [ordered]@{
                head = (Get-ObserverView $shellSnapshot 'head').entry_count
                index = (Get-ObserverView $shellSnapshot 'index').entry_count
                worktree = (Get-ObserverView $shellSnapshot 'worktree').entry_count
            }
        }
        checkout_boundary = [ordered]@{
            current_ref = $mainRef
            head_oid = $checkoutSnapshot.observer.git.head_oid
            index_oid = $checkoutSnapshot.observer.git.index_oid
            index_matches_head_tree = $indexMatchesCheckout
            feature_ref_oid = $featureRefOid
        }
        integrity = [ordered]@{
            fixture_local_config_unchanged = ($configAfter -ceq $configBefore)
            fixture_local_config_sha256 = $configAfter
            default_hook_inventory_unchanged = ($defaultHooksAfter -ceq $defaultHooksBefore)
            default_hook_inventory_sha256 = $defaultHooksAfter
            pilot_hook_unchanged = ($ownedHookAfter -ceq $ownedHookBefore)
            pilot_hook_sha256 = $ownedHookAfter
            no_user_hook_or_config_path_used = $true
        }
        fixture_commit_oids = [ordered]@{
            no_hook = $noHookOid
            nonzero_hook = $failingHookOid
            signal_write_failure = $writeFailureOid
            missed_hook = $missedHookOid
            shell_edit = $shellCommitOid
        }
    }
    if (-not [string]::IsNullOrWhiteSpace($EvidencePath)) {
        $evidenceFullPath = [System.IO.Path]::GetFullPath($EvidencePath)
        if (Test-Path -LiteralPath $evidenceFullPath) {
            throw 'Evidence path already exists; choose a new task-owned path rather than overwrite it.'
        }
        $evidenceParent = Split-Path -Parent $evidenceFullPath
        if (-not (Test-Path -LiteralPath $evidenceParent -PathType Container)) {
            throw 'Evidence parent directory does not exist.'
        }
        $evidenceJson = ConvertTo-Json -InputObject $evidence -Depth 8 -Compress
        [System.IO.File]::WriteAllText($evidenceFullPath, $evidenceJson, [System.Text.UTF8Encoding]::new($false))
        $evidenceDigest = (Get-FileHash -LiteralPath $evidenceFullPath -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Output "Filtered fixture evidence saved (sha256=$evidenceDigest)."
    }
    Write-Output 'Native Windows Git signal fixture passed end-to-end: post-commit hook -> filtered signal consumer -> observer batch, plus missing/missed signal, shell edit, checkout, and fixture integrity.'
}
finally {
    if ($null -eq $previousSignalPath) {
        Remove-Item Env:AW_SWE_GIT_SIGNAL_PATH -ErrorAction SilentlyContinue
    }
    else {
        $env:AW_SWE_GIT_SIGNAL_PATH = $previousSignalPath
    }
    if ($createdRunRoot -and (Test-Path -LiteralPath $runRoot -PathType Container)) {
        Remove-Item -LiteralPath $runRoot -Recurse -Force
    }
}
